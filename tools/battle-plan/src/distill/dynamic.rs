//! 只比较独立的触发证据与预约队列。这里的结果不返回到排程和时钟评分。
mod sources;

use super::{Observed, Sample, Schedule, Spawns, ordering::dispatch, spawns, summons};
use serde::Serialize;
use serde_json::{Value, json};
use sources::Source;
pub(super) use sources::Sources;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const TREE: &str = "trap_106_smtree";
pub(super) const DREAM: &str = "enemy_10252_dctmcn";
const SNOW: &str = "enemy_2047_smtree";
const FOUNTAIN: &str = "enemy_10154_mnmblx";

#[derive(Default)]
pub(super) struct Capture {
    pub(super) pending: Option<(u64, usize, Option<u32>)>,
    pub(super) deployments: usize,
    pub(super) adjacent: BTreeSet<usize>,
    pub(super) tree_casts: BTreeSet<u64>,
    pub(super) first_hits: BTreeMap<String, BTreeMap<u64, (usize, Option<u32>)>>,
}

struct Estimate {
    expected: Option<usize>,
    checked: Option<usize>,
    consistent: bool,
    detail: Value,
}

impl Source {
    fn estimate(
        &self,
        id: &str,
        obs: &Observed,
        trace: &Capture,
        callbacks: &[(usize, Option<u32>)],
    ) -> Estimate {
        let births = callbacks.iter().copied();
        match self {
            Self::Deployment { places, .. } => {
                let paired = trace.adjacent.len();
                let unmatched: Vec<_> = births
                    .filter(|(i, _)| !trace.adjacent.contains(i))
                    .collect();
                Estimate {
                    expected: Some(trace.deployments + places.len()),
                    checked: Some(paired),
                    consistent: trace.deployments == paired,
                    detail: json!({"char_deployments":trace.deployments,"adjacent_same_tick":paired,
                        "scripted_places":places.len(),"unpaired_index_and_observed_tick":unmatched}),
                }
            }
            Self::Snow { visible, .. } => {
                let casts = trace.tree_casts.len();
                let at_start = births.filter(|(_, t)| *t == Some(0)).count();
                Estimate {
                    expected: Some(*visible),
                    checked: Some(casts.min(at_start)),
                    consistent: casts == *visible && at_start >= casts,
                    detail: json!({"distinct_cast_instances_at_zero":casts,"spawns_at_zero":at_start}),
                }
            }
            Self::DropShell { parent } => {
                let mut hits: Vec<_> = trace
                    .first_hits
                    .get(parent)
                    .into_iter()
                    .flat_map(|v| v.values().copied())
                    .collect();
                hits.sort_unstable();
                // 只验证是否存在按先后顺序配对的可能。不能从数量差或观测时差决定扣几只。
                let mut after = births;
                let mut pairs = Vec::new();
                for &(cursor, hit) in &hits {
                    let Some((index, tick)) = after.find(|(i, _)| *i >= cursor) else {
                        break;
                    };
                    pairs.push((hit, index, tick));
                }
                let parents = obs.spawned.get(parent).copied().unwrap_or(0);
                Estimate {
                    expected: Some(hits.len()),
                    checked: Some(pairs.len()),
                    consistent: hits.len() as u64 <= parents && pairs.len() == hits.len(),
                    detail: json!({"parent_spawns":parents,
                        "possible_pairs_hit_tick_spawn_index_spawn_tick":pairs}),
                }
            }
            Self::Periodic { .. } => Estimate {
                expected: None,
                checked: None,
                consistent: true,
                detail: json!({"missing":"operator_effect_and_periodic_trigger"}),
            },
            Self::Lasso { parent, .. } => {
                let parents = obs.spawned.get(parent).copied().unwrap_or(0);
                Estimate {
                    expected: None,
                    checked: None,
                    consistent: parents > 0 || !obs.summon_finishes.contains_key(id),
                    detail: json!({"parent_spawns":parents,"missing":"completed_channel"}),
                }
            }
        }
    }
}

#[derive(Default, Serialize)]
struct Totals {
    battles: usize,
    observed: u64,
    scheduled: u64,
    finished: u64,
    marked_finishes: u64,
    with_trigger_estimate: usize,
    expected: Option<usize>,
    checked: Option<usize>,
}

#[derive(Default, Serialize)]
struct Trials {
    inconsistent: usize,
    empty_remainder: usize,
    compared: usize,
    prefix_possible: usize,
    unique_alignment: usize,
    full_schedule_possible: usize,
}

impl Trials {
    fn compare(
        &mut self,
        queue: &[&String],
        obs: &Observed,
        removals: &Spawns,
        consistent: bool,
    ) -> Value {
        let mut remaining = obs.spawned.clone();
        let valid = consistent
            && removals.iter().all(|(id, &n)| {
                let Some(left) = remaining.get_mut(id) else {
                    return n == 0;
                };
                let Some(after) = left.checked_sub(n) else {
                    return false;
                };
                *left = after;
                true
            });
        if !valid {
            self.inconsistent += 1;
            return json!({"requested":removals,"prefix_possible":null,"reason":"inconsistent_trigger_counts"});
        }
        remaining.retain(|_, n| *n > 0);
        let n = remaining.values().sum::<u64>() as usize;
        if n == 0 {
            self.empty_remainder += 1;
            return json!({"removed":removals,"remaining":0,"prefix_possible":null,"reason":"empty_remainder"});
        }
        let planned = &queue[..n.min(queue.len())];
        let mut counts = Spawns::new();
        for &key in planned {
            *counts.entry(key.clone()).or_default() += 1;
        }
        // 即使另一种敌人有未解释的出生，仍单列同类静态槽位的歧义。数量不合不能通过前缀核对。
        let embedding = summons::align(planned, &obs.spawn_order);
        let matched = embedding.filter(|_| counts == remaining);
        let surplus: u64 = remaining
            .iter()
            .map(|(id, n)| n.saturating_sub(counts.get(id).copied().unwrap_or(0)))
            .sum();
        self.compared += 1;
        self.prefix_possible += usize::from(matched.is_some());
        self.unique_alignment += usize::from(matched == Some(0));
        self.full_schedule_possible += usize::from(matched.is_some() && n == queue.len());
        json!({"removed":removals,"remaining":n,"prefix_possible":matched.is_some(),
            "same_count_as_full_schedule":n == queue.len(),"ambiguous_slots":matched,
            "order_only":{"scheduled_slots":planned.len(),"embedded":embedding.is_some(),"ambiguous_slots":embedding},
            "unexplained_excess":surplus,
            "count_differences":spawns::compare_counts(&counts,&remaining).1})
    }
}

#[derive(Default, Serialize)]
pub(super) struct Summary {
    battles: usize,
    unavailable: usize,
    by_enemy: BTreeMap<String, Totals>,
    marked_or_adjacent: Trials,
    trigger_hypothesis: Trials,
}

impl Summary {
    pub(super) fn add(
        &mut self,
        plan: &Schedule,
        obs: &Observed,
        sample: &Sample,
    ) -> Option<Value> {
        let Some(sources) = &plan.dynamic else {
            self.unavailable += 1;
            return Some(json!({"unavailable":"ambiguous_or_missing_sources"}));
        };
        if sources.0.is_empty() {
            return None;
        }
        self.battles += 1;
        let mut evidence = Spawns::new();
        let mut hypothesis = Spawns::new();
        let mut consistent = true;
        let mut details = BTreeMap::new();
        for (id, source) in &sources.0 {
            let count = |table: &Spawns| table.get(id).copied().unwrap_or(0);
            let observed = count(&obs.spawned);
            let scheduled = count(&plan.expected);
            let finished = count(&obs.finished);
            let marked = count(&obs.summon_finishes);
            let callbacks: Vec<_> = obs
                .spawn_order
                .iter()
                .zip(&sample.spawn)
                .enumerate()
                .filter_map(|(i, (key, tick))| (key == id).then_some((i, *tick)))
                .collect();
            let estimate = source.estimate(id, obs, &sample.dynamic, &callbacks);
            let adjacent = if id == DREAM {
                sample.dynamic.adjacent.len() as u64
            } else {
                0
            };
            let minimum = marked.max(adjacent);
            let projected = estimate.expected.map_or(minimum, |n| n as u64);
            let valid = estimate.consistent && projected >= minimum && projected <= observed;
            consistent &= valid;
            evidence.insert(id.clone(), minimum);
            hypothesis.insert(id.clone(), projected);
            let totals = self.by_enemy.entry(id.clone()).or_default();
            totals.battles += 1;
            totals.observed += observed;
            totals.scheduled += scheduled;
            totals.finished += finished;
            totals.marked_finishes += marked;
            totals.with_trigger_estimate += usize::from(estimate.expected.is_some());
            if let Some(n) = estimate.expected {
                *totals.expected.get_or_insert(0) += n;
            }
            if let Some(n) = estimate.checked {
                *totals.checked.get_or_insert(0) += n;
            }
            details.insert(id,json!({"source":source,"observed":observed,"scheduled":scheduled,
                "spawn_index_and_observed_tick":callbacks,
                "finished":finished,"marked_finishes":marked,"trigger_expected":estimate.expected,
                "trigger_checked":estimate.checked,"trigger_consistent":estimate.expected.map(|_|valid),
                "evidence":estimate.detail}));
        }
        let mut report = json!({"by_enemy":details,"verified":false});
        if let (Some(order), Some(slots)) = (&plan.order, &plan.slots) {
            let queue: Vec<_> = dispatch(slots).into_iter().map(|i| &order[i]).collect();
            report["marked_or_adjacent"] = self
                .marked_or_adjacent
                .compare(&queue, obs, &evidence, true);
            report["trigger_hypothesis"] =
                self.trigger_hypothesis
                    .compare(&queue, obs, &hypothesis, consistent);
        } else {
            self.unavailable += 1;
            report["unavailable"] = "ambiguous_dispatch".into();
        }
        Some(report)
    }
}
