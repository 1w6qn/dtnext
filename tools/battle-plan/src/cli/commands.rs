use super::{
    Action, Scenario, Solve, batch, budget, explain, get_obs, inspect, load_plan, micros, output,
    practice, print, session, solve, stream, workshop,
};
use crate::{Catalog, DISCLAIMER, MODEL, Observation, Plan, Stage, variants};
use anyhow::{Context, Result, ensure};
use dtnext_plan_stream::Budget;
use serde_json::{Value, json};
use std::{path::Path, time::Instant};

impl Action {
    pub(super) fn execute(
        self,
        catalog: Catalog,
        catalog_us: u64,
        roster: Option<&Path>,
    ) -> Result<()> {
        match self {
            Self::Motions { out } => {
                super::analysis::large(catalog.motion_index()?, out.as_deref())
            }
            Self::Archives {
                input,
                out,
                normalize: true,
            } => super::analysis::large(
                crate::evidence::normalized_archives(&catalog, &input)?,
                out.as_deref(),
            ),
            Self::Receipt { .. }
            | Self::Audit { .. }
            | Self::Archives { .. }
            | Self::Compare { .. } => self.without_catalog().context("missing_evidence_command")?,
            Self::Simulate(config) => config.execute(&catalog),
            Self::Sensitivity { input, out } => {
                let input = super::analysis::read_json(&input)?;
                let report = crate::frames::sensitivity(&catalog, &input, &Budget::unlimited())?;
                output::report(&report, out.as_deref())
            }
            Self::Timing {
                plan,
                input,
                skill,
                out,
            } => {
                let b = Budget::unlimited();
                let report = if let Some(path) = plan {
                    let p = load_plan(&path)?;
                    let stage = catalog.plan_stage(&p, &b)?;
                    crate::frames::skill_timing(&stage, &p, skill, &b)?
                } else {
                    let input =
                        super::analysis::read_json(input.as_deref().context("missing_input")?)?;
                    crate::frames::input_timing(&catalog, &input, skill, &b)?
                };
                output::report(&report, out.as_deref())
            }
            Self::Batch { input, out } => super::analysis::batch(&catalog, &input, out.as_deref()),
            Self::Coverage {
                previous,
                evidence,
                matrix,
                out,
            } => super::analysis::large(
                crate::coverage::inventory_with_matrix(
                    &catalog,
                    previous.as_deref(),
                    &evidence,
                    matrix.as_deref(),
                )?,
                out.as_deref(),
            ),
            Self::Distill { input, out } => super::analysis::large(
                crate::distill::distill(&catalog, &input, &Budget::unlimited())?,
                out.as_deref(),
            ),
            Self::Bench {
                plan,
                jobs,
                repeats,
                out,
            } => {
                let plans = plan
                    .iter()
                    .map(|p| load_plan(p))
                    .collect::<Result<Vec<_>>>()?;
                let report = crate::bench::measure(
                    &catalog,
                    &plans,
                    jobs as usize,
                    repeats as usize,
                    &Budget::unlimited(),
                )?;
                output::report(&report, out.as_deref())
            }
            Self::Catalog { prefix, operators } => print(&catalog_report(
                &catalog,
                prefix.as_deref(),
                operators,
                catalog_us,
            )),
            Self::Variants { stage } => print(&variant_report(&catalog, &stage)?),
            Self::Robust {
                stage,
                limits,
                rounds,
                seeds,
                budget_ms,
                out,
            } => {
                let budget = budget(Instant::now(), budget_ms)?;
                if !seeds.battle_seeds.is_empty() {
                    let report = catalog.robust_seeds(
                        &stage,
                        &seeds.battle_seeds,
                        limits,
                        rounds,
                        seeds.jobs as usize,
                        &budget,
                    )?;
                    return output::report(&report, out.as_deref());
                }
                ensure!(
                    catalog.battle_seed.is_none(),
                    "单个战斗种子请用 solve，跨种子请用 robust --battle-seeds"
                );
                let report = variants::robust(&catalog, &stage, limits, rounds, &budget)?;
                output::report(&report, out.as_deref())
            }
            Self::Inspect(scenario) => print(&scenario.inspect(&catalog)?),
            Self::Solve(config) => config.execute(&catalog, catalog_us),
            Self::Adjust(edit) => print(&edit.apply(&catalog)?),
            Self::Verify { plan, seeds, .. } if !seeds.battle_seeds.is_empty() => {
                let plan = plan.read(&catalog)?;
                let report = catalog.verify_seeds(
                    &plan,
                    &seeds.battle_seeds,
                    seeds.jobs as usize,
                    &Budget::unlimited(),
                )?;
                print(&report)?;
                ensure!(report.all_model_perfect, "not_all_battle_seeds_perfect");
                Ok(())
            }
            Self::Verify {
                plan,
                all_variants: true,
                ..
            } => verify_all(&catalog, &plan.read(&catalog)?),
            Self::Verify { plan, practice, .. } => {
                let plan = plan.read(&catalog)?;
                print(&verify(&catalog, &plan, practice, roster)?)
            }
            Self::Show { plan } => output::sheet(&catalog, &plan.read(&catalog)?),
            Self::Margin { plan, frames } => {
                let plan = plan.read(&catalog)?;
                let budget = Budget::unlimited();
                let stage = catalog.plan_stage(&plan, &budget)?;
                print(&crate::margin(&stage, &plan, frames, &budget)?)
            }
            Self::Checkpoint { plan, tick, out } => {
                let plan = plan.read(&catalog)?;
                let budget = Budget::unlimited();
                let stage = catalog.plan_stage(&plan, &budget)?;
                let observation = plan.checkpoint(&stage, tick, &budget)?;
                output::report(&observation, out.as_deref())
            }
            Self::Stream {
                stage,
                variant,
                limits,
            } => {
                let budget = Budget::unlimited();
                let prepared = catalog
                    .stage(&stage)
                    .and_then(|entry| catalog.prepare(entry, variant, &budget))
                    .map_err(explain)?;
                drop(catalog);
                stream(prepared, limits)
            }
            Self::Polish(config) => {
                let summary =
                    output::with_catalog_time(batch::polish(&catalog, config)?, catalog_us);
                print(&summary)?;
                ensure!(
                    summary["errors"].as_array().is_some_and(Vec::is_empty),
                    "部分方案复验或写出失败，详见 errors"
                );
                Ok(())
            }
            Self::Sweep(config) => {
                let summary = batch::execute(&catalog, config)?;
                print(&output::with_catalog_time(summary, catalog_us))
            }
        }
    }
}

fn catalog_report(
    catalog: &Catalog,
    prefix: Option<&str>,
    operators: bool,
    catalog_us: u64,
) -> Value {
    let roster = catalog.roster();
    let mut report = json!({
        "model": MODEL,
        "scope": DISCLAIMER,
        "catalog_us": catalog_us,
        "release": catalog.release,
        "version": catalog.version,
        "client_version":catalog.client_version,
        "battle_seed":catalog.battle_seed,
        "context":catalog.context,
        "mechanism_inventory":"coverage",
        "package": catalog.package_hash(),
        "coverage": catalog.inventory,
        "roster_hash": roster.hash,
        "max_base": roster.max_base,
        "maxed": roster.maxed,
    });
    if let Some(prefix) = prefix {
        report["stages"] = json!(
            catalog
                .entries
                .values()
                .filter(|entry| entry.id.starts_with(prefix))
                .collect::<Vec<_>>()
        );
    }
    if operators {
        report["operators"] = json!(roster.ops);
        report["omitted"] = json!(roster.omitted);
    }
    report
}

fn variant_report(catalog: &Catalog, stage: &str) -> Result<Value> {
    let (identity, deck) = catalog.variants(stage, &Budget::unlimited())?;
    Ok(json!({
        "identity": identity,
        "scope": DISCLAIMER,
        "client_verified": false,
        "assumption": variants::ASSUMPTION,
        "max_exhaustive_cases": variants::MAX_CASES,
        "deck": deck,
    }))
}

impl Scenario {
    fn inspect(&self, catalog: &Catalog) -> Result<Value> {
        let entry = catalog.stage(&self.stage)?;
        if let Some(report) = catalog.inspect_racing(entry)? {
            ensure!(
                self.variant.is_none() && self.observation.is_none(),
                "赛虫只核对赛道配置与开赛名单，暂不接受 --variant 或 --observation"
            );
            return Ok(serde_json::to_value(report)?);
        }
        let stage = Stage::load_variant(catalog, entry, &Budget::unlimited(), self.variant)
            .map_err(explain)?;
        inspect(&stage, &get_obs(self.observation.as_deref())?)
    }

    fn matches(&self, catalog: &Catalog, plan: &Plan) -> Result<bool> {
        Ok(plan.identity.stage == catalog.stage(&self.stage)?.id
            && plan.identity.variant == self.variant
            && plan.identity.battle_seed == catalog.battle_seed
            && plan.identity.spawn_clock == catalog.spawn_clock
            && plan.identity.context == catalog.context)
    }
}

impl Solve {
    fn observation(&self, catalog: &Catalog, prior: Option<&Plan>) -> Result<Observation> {
        if let Some(plan) = prior {
            ensure!(
                self.scenario.matches(catalog, plan)?,
                "继续搜索时关卡、分支、战斗种子或生效条件不符"
            );
            catalog.verify(plan, &Budget::unlimited())?;
            return Ok(plan.observation.clone());
        }
        if let (Some(path), Some(tick)) = (self.lock_plan.as_deref(), self.lock_through) {
            let plan = load_plan(path)?;
            ensure!(
                self.scenario.matches(catalog, &plan)?,
                "锁定开局与当前关卡、分支、战斗种子或生效条件不符"
            );
            let budget = Budget::unlimited();
            let stage = catalog.plan_stage(&plan, &budget)?;
            return plan.checkpoint(&stage, tick, &budget);
        }
        get_obs(self.scenario.observation.as_deref())
    }

    fn execute(self, catalog: &Catalog, catalog_us: u64) -> Result<()> {
        let prior = self.resume_plan.as_deref().map(load_plan).transpose()?;
        let observation = self.observation(catalog, prior.as_ref())?;
        let mut solved = solve(
            catalog,
            catalog.stage(&self.scenario.stage)?,
            self.scenario.variant,
            self.limits,
            self.budget_ms,
            session::Input {
                observation,
                prior,
                first_clear: self.first_clear,
                pause: self.pause_file,
            },
            self.compact,
        )?;
        if self.review
            && let Some(plan) = &solved.plan
        {
            let stage = catalog.plan_stage(plan, &Budget::unlimited())?;
            workshop::review(&stage, &mut solved)?;
        }
        output::solution(catalog, solved, self.out.as_deref(), self.sheet, catalog_us)
    }
}

fn verify_all(catalog: &Catalog, plan: &Plan) -> Result<()> {
    let certificate = variants::verify_all(catalog, plan, &Budget::unlimited())?;
    print(&json!({
        "scope": DISCLAIMER,
        "client_verified": false,
        "verified": certificate.all_model_perfect,
        "identity": plan.identity,
        "certificate": certificate,
    }))?;
    ensure!(certificate.all_model_perfect, "not_all_variants_perfect");
    Ok(())
}

fn verify(catalog: &Catalog, plan: &Plan, practice: bool, roster: Option<&Path>) -> Result<Value> {
    let budget = Budget::unlimited();
    let stage = catalog.verify(plan, &budget)?;
    let mut result = json!({
        "verified": true,
        "assessment":plan.assessment,
        "draws":stage.draws,
        "client_verified": false,
        "scope": DISCLAIMER,
        "identity": plan.identity,
        "warnings": stage.warnings,
        "actions": plan.actions.len(),
        "skills": plan.skills.len(),
        "outcome": plan.outcome,
        "fingerprint": plan.fingerprint,
        "replay_us": micros(budget.elapsed()),
    });
    if practice {
        result["practice"] = practice::seal(
            catalog,
            &stage,
            plan,
            roster.context("演习需指定所选存档的 --roster 快照")?,
        )?;
    }
    Ok(result)
}
