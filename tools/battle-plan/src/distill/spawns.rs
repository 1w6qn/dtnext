use super::{
    Catalog, Entry, Observed, Spawns,
    ordering::{Ordering, Slot},
    quantities::{Envelope, Quantities},
    record::SampleResult,
};
use crate::Stage;
use dtnext_plan_stream::Budget;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub(super) struct Stats {
    pub hp: i32,
    pub defense: i32,
    pub res: i32,
    pub regenerates: bool,
    pub threshold_gap: Option<&'static str>,
    life: Option<i32>,
}

struct Profile {
    life: i32,
    enemies: BTreeMap<String, Stats>,
}

pub(super) struct Schedule {
    pub asset: String,
    pub candidates: Vec<String>,
    pub seed: i32,
    pub random: bool,
    pub expected: Spawns,
    pub slots: Option<Vec<Slot>>,
    pub envelope: Option<Envelope>,
    pub schedule_warnings: BTreeSet<String>,
    pub(super) dynamic: Option<super::dynamic::Sources>,
    pub(super) order: Option<Vec<String>>,
    pub(super) arrivals: Option<Vec<Option<u32>>>,
    profiles: Vec<Profile>,
}

impl Schedule {
    pub fn load(
        c: &Catalog,
        e: &Entry,
        seed: i32,
        seen: &Observed,
        clock: &super::anchors::Capture,
        budget: &Budget,
    ) -> SampleResult<Self> {
        let mut schedule_warnings = BTreeSet::new();
        if !e.available {
            return Err("missing_level");
        }
        let stage =
            Stage::load_battle(c, e, budget, None, Some(seed), &c.context).map_err(|_| {
                if budget.should_stop() {
                    "interrupted"
                } else {
                    "unsupported_stage"
                }
            })?;
        let random = !stage.draws.is_empty();
        let sequence: Vec<_> = stage
            .waves
            .iter()
            .flat_map(|w| &w.spawns)
            .map(|s| stage.enemies[s.enemy].id.clone())
            .collect();
        let counts = count(&sequence);
        let timing = Slot::collect(&stage);
        let exits = clock.unopposed(&stage, budget);
        schedule_warnings.extend(
            stage
                .warnings
                .iter()
                .filter(|s| {
                    matches!(
                        s.as_str(),
                        "conditional_branches_not_simulated"
                            | "missing_mode_context"
                            | "scripted_devices_not_simulated"
                            | "local_weighted_rng_unverified"
                            | "missing_rogue_battle_zero_seed_empty_boxes_trial"
                            | "rogue_retained_choices_and_mimics_unverified"
                            | "blank_spawn_as_empty_choice"
                    )
                })
                .cloned(),
        );
        let limits = match Envelope::load(c, e, &stage, &counts, seen, budget) {
            Ok(bounds) => Some(bounds),
            Err(_) if budget.should_stop() => return Err("interrupted"),
            Err(_) => {
                schedule_warnings.insert("spawn_choice_counts_unavailable".into());
                None
            }
        };
        let dynamic = super::dynamic::Sources::load(c, e, &stage, &counts);
        let enemies = stage
            .enemies
            .into_iter()
            .map(|e| {
                let threshold_gap = super::thresholds::unsupported_enemy(&e);
                (
                    e.id,
                    Stats {
                        hp: e.hp,
                        defense: e.defense,
                        res: e.res,
                        regenerates: e.regeneration > 0.,
                        threshold_gap,
                        life: e.life,
                    },
                )
            })
            .collect();
        Ok(Self {
            asset: e.asset.clone(),
            candidates: vec![e.id.clone()],
            seed,
            random,
            expected: counts,
            order: Some(sequence),
            arrivals: exits,
            slots: Some(timing),
            envelope: limits,
            schedule_warnings,
            dynamic,
            profiles: vec![Profile {
                life: stage.rules.hp,
                enemies,
            }],
        })
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.random |= other.random;
        self.candidates.extend(other.candidates);
        self.profiles.extend(other.profiles);
        self.schedule_warnings.extend(other.schedule_warnings);
        if self.dynamic != other.dynamic {
            self.dynamic = None;
        }
        if self.order != other.order {
            self.order = None;
        }
        if self.slots != other.slots {
            self.slots = None;
        }
        if self.arrivals != other.arrivals {
            self.arrivals = None;
        }
        if self.envelope != other.envelope {
            self.schedule_warnings
                .insert("ambiguous_spawn_choices".into());
            self.envelope = None;
        }
    }

    pub(super) fn candidate_enemies(
        &self,
    ) -> impl Iterator<Item = (&str, &BTreeMap<String, Stats>)> {
        self.candidates
            .iter()
            .map(String::as_str)
            .zip(self.profiles.iter().map(|p| &p.enemies))
    }

    pub fn bounds(&self, id: &str, stat: impl Fn(&Stats) -> i32) -> Option<(i32, i32)> {
        self.profiles
            .iter()
            .try_fold((i32::MAX, i32::MIN), |(lo, hi), cfg| {
                let value = stat(cfg.enemies.get(id)?);
                Some((lo.min(value), hi.max(value)))
            })
    }

    fn remaining_life(&self, obs: &Observed) -> Option<Vec<i64>> {
        if obs.leaks != obs.leaked.values().sum::<u64>() || obs.nonstandard_finishes != 0 {
            return None;
        }
        self.profiles
            .iter()
            .map(|cfg| {
                obs.leaked
                    .iter()
                    .try_fold(i64::from(cfg.life), |hp, (id, leaks)| {
                        Some(hp - i64::from(cfg.enemies.get(id)?.life?) * *leaks as i64)
                    })
            })
            .collect()
    }
}

pub(super) fn count(order: &[String]) -> Spawns {
    let mut counts = Spawns::new();
    for id in order {
        *counts.entry(id.clone()).or_default() += 1;
    }
    counts
}

pub(super) fn compare_counts(expected: &Spawns, observed: &Spawns) -> (u64, Value) {
    let mut error = 0;
    let mut differences = BTreeMap::new();
    for id in expected
        .keys()
        .chain(observed.keys())
        .collect::<BTreeSet<_>>()
    {
        let a = expected.get(id).copied().unwrap_or(0);
        let b = observed.get(id).copied().unwrap_or(0);
        if a != b {
            error += a.abs_diff(b);
            differences.insert(id, json!({"expected":a,"observed":b}));
        }
    }
    (error, json!(differences))
}

#[derive(Default, Serialize)]
struct Comparisons {
    battles: usize,
    equal_by_enemy: usize,
    absolute_by_enemy_error: u64,
    expected_spawns: u64,
    observed_spawns: u64,
}

impl Comparisons {
    fn add(&mut self, planned: &Spawns, actual: &Spawns) -> Value {
        let (error, difference) = compare_counts(planned, actual);
        self.battles += 1;
        self.equal_by_enemy += usize::from(error == 0);
        self.absolute_by_enemy_error += error;
        self.expected_spawns += planned.values().sum::<u64>();
        self.observed_spawns += actual.values().sum::<u64>();
        difference
    }
}

#[derive(Default, Serialize)]
struct Dispatch {
    sampled: usize,
    observed: usize,
    matching_positions: usize,
    matching_prefixes: usize,
    complete: usize,
    exact_complete: usize,
}

#[derive(Default, Serialize)]
pub(super) struct SpawnScore {
    dispatch: Dispatch,
    summons: super::summons::Reconciliation,
    random_dispatch: Dispatch,
    by_result: BTreeMap<&'static str, usize>,
    by_exit_evidence: BTreeMap<&'static str, usize>,
    balanced_by_enemy: usize,
    observed_prefix: Comparisons,
    pub ordering: Ordering,
    quantities: Quantities,
    same_prefix_order: usize,
    ambiguous_prefix_order: usize,
    no_observed_spawns: usize,
    explicit_wins: Comparisons,
}

impl SpawnScore {
    pub fn compare(&mut self, plan: &Schedule, obs: &Observed) -> (Value, bool) {
        let result = match obs.result {
            Some(true) => "win",
            Some(false) => "loss",
            None => "unknown",
        };
        *self.by_result.entry(result).or_default() += 1;
        let remaining = plan.remaining_life(obs);
        let finished = obs.kills + obs.leaks + obs.other_finishes;
        let actual = obs.spawn_order.len();
        let balanced = actual > 0 && obs.spawned == obs.finished && finished == actual as u64;
        self.balanced_by_enemy += usize::from(balanced);
        let evidence = if remaining
            .as_ref()
            .is_some_and(|list| list.iter().all(|&n| n <= 0))
        {
            "life_exhausted_in_all_candidates"
        } else if actual == 0 {
            "no_spawns"
        } else if balanced {
            "balanced_exits"
        } else {
            "unbalanced_exits"
        };
        *self.by_exit_evidence.entry(evidence).or_default() += 1;
        let summons = self.summons.compare(plan, obs);
        let mut compatible = false;
        let observed_prefix = if actual == 0 {
            self.no_observed_spawns += 1;
            None
        } else if let Some(order) = &plan.order {
            let prefix = &order[..actual.min(order.len())];
            let common = prefix
                .iter()
                .zip(&obs.spawn_order)
                .take_while(|(a, b)| a == b)
                .count();
            let planned = count(prefix);
            let (mismatch, ordering, aligned) =
                self.ordering
                    .add(plan, obs, order, common, planned == obs.spawned);
            compatible = aligned;
            let queued=plan.slots.as_deref().map(|slots| {
                let sequence=super::ordering::dispatch(slots);
                let matched=sequence.iter().zip(&obs.spawn_order).take_while(|(i,key)|&order[**i]==*key).count();
                let exact=matched==actual;
                let totals = if plan.random { &mut self.random_dispatch } else { &mut self.dispatch };
                totals.sampled+=1;
                totals.matching_prefixes+=usize::from(exact);
                totals.complete+=usize::from(order.len()==actual);
                totals.exact_complete+=usize::from(exact && order.len()==actual);
                totals.observed+=actual;
                totals.matching_positions+=sequence.iter().zip(&obs.spawn_order).filter(|(i,key)|&order[**i]==*key).count();
                compatible|=exact && !plan.random;
                let difference=if exact { None } else {
                    let expected=sequence.get(matched).map(|&i|json!({"enemy":order[i],"slot":slots[i]}));
                    Some(json!({"index":matched,"expected":expected,"observed":obs.spawn_order[matched]}))
                };
                json!({"common_length":matched,"first_order_difference":difference,
                    "matches_observed_prefix":exact,"complete":order.len()==actual})
            });
            self.same_prefix_order += usize::from(mismatch.is_none());
            let diff = self.observed_prefix.add(&planned, &obs.spawned);
            let quantities = self.quantities.add(plan, obs, &planned);
            Some(
                json!({"common_length":common,"first_order_difference":mismatch,
                "ordering":ordering,"dispatch":queued,"quantities":quantities,
                "count_differences":diff, "unobserved_tail":order.len().saturating_sub(actual)}),
            )
        } else {
            self.ambiguous_prefix_order += 1;
            None
        };
        let complete = (obs.result == Some(true))
            .then(|| self.explicit_wins.add(&plan.expected, &obs.spawned));
        (
            json!({"result":result, "exit_evidence":evidence, "balanced_by_enemy":balanced,
            "candidate_lives_after_leaks":remaining,"seen_minus_finished":actual as i64-finished as i64,
            "summons":summons,"scheduled_total":plan.expected.values().sum::<u64>(),"observed_prefix":observed_prefix,
            "full_schedule_differences":complete}),
            compatible,
        )
    }
}
