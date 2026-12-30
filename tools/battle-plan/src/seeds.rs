//! 同一套固定操作在指定战斗种子上的本地复验，搜索随机数只控制提案顺序。
use crate::{
    Catalog, End, Entry, Observation, Options, Outcome, Plan, Prepared, Stage, World,
    flow::{Budget, Quality, Stop},
    frames::{self, Assessment, Order},
    variants::Draw,
};
use anyhow::{Result, anyhow, ensure};
use dtnext_data::resources::sha256;
use serde::Serialize;
use std::{collections::BTreeSet, sync::Arc, thread};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SeedStatus {
    Unchecked,
    Unsupported,
    Incomplete,
    Failed,
    Perfect,
}

#[derive(Serialize)]
pub struct SeedResult {
    pub battle_seed: i32,
    pub input_hash: Option<String>,
    pub status: SeedStatus,
    pub reason: Option<String>,
    pub tick: Option<u32>,
    pub draws: Vec<Draw>,
    pub outcome: Option<Outcome>,
    pub assessment: Option<Assessment>,
    pub fingerprint: Option<String>,
}

impl SeedResult {
    fn unchecked(battle_seed: i32) -> Self {
        Self {
            battle_seed,
            input_hash: None,
            status: SeedStatus::Unchecked,
            reason: None,
            tick: None,
            draws: Vec::new(),
            outcome: None,
            assessment: None,
            fingerprint: None,
        }
    }

    fn replay(&mut self, batch: &Batch<'_>, plan: &Plan, orders: &[Order]) -> Result<()> {
        use SeedStatus::*;
        let b = batch.budget;
        let stage = Stage::load_battle(
            batch.catalog,
            batch.entry,
            b,
            None,
            Some(self.battle_seed),
            &plan.identity.context,
        )?;
        self.input_hash = Some(frames::hash(&stage.identity, orders)?);
        let mut world = World::observe(&stage, &plan.observation, b)?;
        let replay = world.replay(&stage, &plan.actions, &plan.skills, b);
        if b.should_stop() {
            return Ok(());
        }
        match replay {
            Ok(outcome) => {
                let result = Plan::create(
                    &stage,
                    &plan.observation,
                    plan.actions.clone(),
                    plan.skills.clone(),
                    outcome,
                )?;
                self.status = match result.outcome.end {
                    _ if !result.assessment.gaps.is_empty() => Incomplete,
                    End::Perfect => Perfect,
                    End::Stalled => Unsupported,
                    End::AwaitingInput => Incomplete,
                    End::Cleared | End::Defeat | End::Timeout => Failed,
                };
                self.fingerprint = Some(result.fingerprint);
                self.assessment = Some(result.assessment);
                self.outcome = Some(result.outcome);
            }
            Err(error) => {
                // 固定操作在这局非法或未能播完，不能删改末尾指令来通过复验。
                let assessment = Assessment::new(&stage, &world);
                self.status = if assessment.gaps.is_empty() {
                    Failed
                } else {
                    Incomplete
                };
                self.assessment = Some(assessment);
                self.reason = Some(format!("{error:#}"));
            }
        }
        self.tick = Some(world.tick);
        self.draws = stage.draws;
        Ok(())
    }
}

#[derive(Serialize)]
pub struct Counterexample {
    pub timeline_hash: String,
    pub battle_seed: i32,
    pub tick: Option<u32>,
    pub end: Option<End>,
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct SeedReport {
    pub format: &'static str,
    pub stage: String,
    pub search_seed: Option<u64>,
    pub rounds: u32,
    pub attempts: u64,
    pub rejected: u64,
    pub candidates: u64,
    pub replays: u64,
    pub stop: &'static str,
    pub scope: &'static str,
    pub client_verified: bool,
    pub all_model_perfect: bool,
    pub plan: Option<Plan>,
    pub best_candidate: Option<Plan>,
    pub timeline_hash: Option<String>,
    pub results: Vec<SeedResult>,
    pub perfect_seeds: Vec<i32>,
    pub last_counterexample: Option<Counterexample>,
    pub elapsed_us: u64,
}

// 只给整套操作排序。不同候选各自通过的种子不可合并为一份结论。
fn rank(rows: &[SeedResult]) -> (usize, usize, usize, Option<(Quality, i64)>) {
    let mut perfect = 0;
    let mut cleared = 0;
    let mut checked = 0;
    let mut worst = None;
    for row in rows {
        if matches!(row.status, SeedStatus::Perfect | SeedStatus::Failed) {
            checked += 1;
            perfect += usize::from(row.status == SeedStatus::Perfect);
            cleared += usize::from(row.outcome.as_ref().is_some_and(|o| o.end == End::Cleared));
            let score = row
                .outcome
                .as_ref()
                .map_or((Quality::Partial, i64::MIN), Outcome::rank);
            worst = Some(worst.map_or(score, |old| score.min(old)));
        }
    }
    (perfect, cleared, checked, worst)
}

struct Batch<'a> {
    catalog: &'a Catalog,
    entry: &'a Entry,
    seeds: &'a [i32],
    jobs: usize,
    budget: &'a Budget,
}

impl<'a> Batch<'a> {
    fn new(
        catalog: &'a Catalog,
        key: &str,
        seeds: &'a [i32],
        jobs: usize,
        budget: &'a Budget,
    ) -> Result<Self> {
        ensure!(!seeds.is_empty(), "missing_battle_seeds");
        ensure!(
            seeds.iter().collect::<BTreeSet<_>>().len() == seeds.len(),
            "duplicate_battle_seed"
        );
        ensure!(jobs > 0, "invalid_job_count");
        ensure!(
            catalog.battle_seed.is_none(),
            "single_and_multiple_battle_seeds"
        );
        Ok(Self {
            catalog,
            entry: catalog.stage(key)?,
            seeds,
            jobs: jobs.min(seeds.len()),
            budget,
        })
    }

    fn unchecked(&self) -> Vec<SeedResult> {
        self.seeds
            .iter()
            .copied()
            .map(SeedResult::unchecked)
            .collect()
    }

    fn report(&self, search_seed: Option<u64>) -> SeedReport {
        SeedReport {
            format: "dtnext-battle-seeds-v1",
            stage: self.entry.id.clone(),
            search_seed,
            rounds: 0,
            attempts: 0,
            rejected: 0,
            candidates: 0,
            replays: 0,
            stop: "not_found",
            scope: "仅复验所列战斗种子的同一套固定操作。完美要求零漏敌且无已知机制缺口，未证明客户端一致性。",
            client_verified: false,
            all_model_perfect: false,
            plan: None,
            best_candidate: None,
            timeline_hash: None,
            results: self.unchecked(),
            perfect_seeds: Vec::new(),
            last_counterexample: None,
            elapsed_us: 0,
        }
    }

    fn replay(&self, plan: &Plan) -> Result<Vec<SeedResult>> {
        let mut rows = self.unchecked();
        let orders = frames::plan_orders(plan);
        let run = |rows: &mut [SeedResult]| {
            for row in rows {
                if self.budget.should_stop() {
                    break;
                }
                let result = row.replay(self, plan, &orders);
                if self.budget.should_stop() {
                    *row = SeedResult::unchecked(row.battle_seed);
                    break;
                }
                if let Err(error) = result {
                    row.status = SeedStatus::Unsupported;
                    row.reason = Some(format!("{error:#}"));
                }
            }
        };
        if self.jobs == 1 {
            run(&mut rows);
        } else {
            thread::scope(|scope| -> Result<()> {
                let mut rest = rows.as_mut_slice();
                let mut workers = Vec::new();
                for n in (1..=self.jobs).rev() {
                    let (chunk, tail) = rest.split_at_mut(rest.len().div_ceil(n));
                    rest = tail;
                    workers.push(thread::Builder::new().spawn_scoped(scope, move || run(chunk))?);
                }
                for worker in workers {
                    worker.join().map_err(|_| anyhow!("seed_worker_panicked"))?;
                }
                Ok(())
            })?;
        }
        Ok(rows)
    }

    fn assess(&self, report: &mut SeedReport, plan: Plan, hash: String) -> Result<Option<usize>> {
        let rows = self.replay(&plan)?;
        report.candidates += 1;
        report.replays += rows.iter().filter(|row| row.tick.is_some()).count() as u64;
        let failed = rows.iter().position(|r| r.status == SeedStatus::Failed);
        let incomplete = rows
            .iter()
            .position(|r| !matches!(r.status, SeedStatus::Failed | SeedStatus::Perfect));
        if let Some(index) = failed {
            let row = &rows[index];
            report.last_counterexample = Some(Counterexample {
                timeline_hash: hash.clone(),
                battle_seed: row.battle_seed,
                tick: row
                    .outcome
                    .as_ref()
                    .and_then(|o| o.first_leak)
                    .map(|l| l.tick)
                    .or(row.tick),
                end: row.outcome.as_ref().map(|o| o.end),
                reason: row.reason.clone(),
            });
        }
        if report.best_candidate.is_none() || rank(&rows) > rank(&report.results) {
            report.timeline_hash = Some(hash);
            report.results = rows;
            report.best_candidate = Some(plan);
        }
        Ok(failed.or(incomplete))
    }

    fn finish(&self, mut report: SeedReport, result: Result<()>) -> Result<SeedReport> {
        report.perfect_seeds = report
            .results
            .iter()
            .filter(|r| r.status == SeedStatus::Perfect)
            .map(|r| r.battle_seed)
            .collect();
        if let Some(stop) = self.budget.stop_reason() {
            report.stop = match stop {
                Stop::Cancelled => "cancelled",
                Stop::Superseded => "superseded",
                _ => "deadline",
            };
        } else {
            result?;
            if report
                .best_candidate
                .as_ref()
                .is_some_and(|p| !p.assessment.gaps.is_empty())
            {
                report.stop = "unsupported";
            } else if report.perfect_seeds.len() == self.seeds.len() {
                report.all_model_perfect = true;
                report.plan = report.best_candidate.take();
                report.stop = "perfect";
            } else if report
                .results
                .iter()
                .any(|r| matches!(r.status, SeedStatus::Unsupported | SeedStatus::Incomplete))
            {
                report.stop = "unsupported";
            } else if report.search_seed.is_none() {
                report.stop = "failed";
            }
        }
        report.elapsed_us = self.budget.elapsed().as_micros().min(u64::MAX as u128) as u64;
        Ok(report)
    }
}

fn timeline(plan: &Plan) -> Result<String> {
    Ok(sha256(&serde_json::to_vec(&(&plan.actions, &plan.skills))?))
}

impl Catalog {
    pub fn verify_seeds(
        &self,
        plan: &Plan,
        battle_seeds: &[i32],
        jobs: usize,
        budget: &Budget,
    ) -> Result<SeedReport> {
        ensure!(
            plan.observation == Observation::default(),
            "cross_seed_verification_requires_fresh_start"
        );
        ensure!(
            plan.identity.variant.is_none(),
            "hypothetical_variant_is_not_a_battle_seed"
        );
        let batch = Batch::new(self, &plan.identity.stage, battle_seeds, jobs, budget)?;
        let mut report = batch.report(None);
        let result = self.verify(plan, budget).and_then(|_| {
            batch.assess(&mut report, plan.clone(), timeline(plan)?)?;
            Ok(())
        });
        batch.finish(report, result)
    }

    pub fn robust_seeds(
        &self,
        stage: &str,
        battle_seeds: &[i32],
        options: Options,
        rounds: u32,
        jobs: usize,
        budget: &Budget,
    ) -> Result<SeedReport> {
        ensure!((1..=1024).contains(&rounds), "invalid_round_count");
        let batch = Batch::new(self, stage, battle_seeds, jobs, budget)?;
        let mut report = batch.report(Some(options.seed));
        let mut focus = 0;
        let mut seen = BTreeSet::new();
        let mut search = || -> Result<()> {
            for round in 0..rounds {
                if budget.should_stop() {
                    break;
                }
                report.rounds += 1;
                let prepared = Stage::load_battle(
                    self,
                    batch.entry,
                    budget,
                    None,
                    Some(battle_seeds[focus]),
                    &self.context,
                )
                .and_then(|s| Prepared::new(s, budget));
                let prep = match prepared {
                    Ok(prep) => Arc::new(prep),
                    Err(error) => {
                        if !budget.should_stop() {
                            report.stop = "unsupported";
                            let row = &mut report.results[focus];
                            if row.status == SeedStatus::Unchecked {
                                row.status = SeedStatus::Unsupported;
                                row.reason = Some(format!("{error:#}"));
                            }
                        }
                        break;
                    }
                };
                let seed = options
                    .seed
                    .wrapping_add(u64::from(round).wrapping_mul(0x9e37_79b9_7f4a_7c15));
                let found = prep.plan(
                    Observation::default(),
                    Options { seed, ..options },
                    budget,
                    |_| {},
                )?;
                report.attempts += found.steps.min(u64::from(options.attempts));
                report.rejected += found.rejected;
                let next = (focus + 1) % battle_seeds.len();
                if let Some(best) = found.best {
                    let hash = timeline(&best.plan)?;
                    if seen.insert(hash.clone()) {
                        let failure = batch.assess(&mut report, best.plan, hash)?;
                        if failure.is_none() {
                            break;
                        }
                        focus = failure.filter(|&n| n != focus).unwrap_or(next);
                        continue;
                    }
                }
                focus = next;
            }
            Ok(())
        };
        let result = search();
        batch.finish(report, result)
    }
}
