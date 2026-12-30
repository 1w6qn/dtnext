use super::{Observed, Schedule, Spawns, ordering::dispatch};
use serde::Serialize;
use serde_json::{Value, json};

impl Observed {
    pub(super) fn without_summons(&self) -> Option<Spawns> {
        if self.summon_finishes.is_empty()
            || self.spawned != self.finished
            || self.spawn_order.len() as u64 != self.kills + self.leaks + self.other_finishes
        {
            return None;
        }
        let mut counts = self.spawned.clone();
        for (key, n) in &self.summon_finishes {
            let total = counts.get_mut(key)?;
            *total = total.checked_sub(*n)?;
        }
        counts.retain(|_, n| *n > 0);
        Some(counts)
    }
}

#[derive(Default, Serialize)]
pub(super) struct Reconciliation {
    marked: usize,
    balanced: usize,
    schedule_available: usize,
    prefix_possible: usize,
    unique_alignment: usize,
}

// 退场带有召唤标记，出生没有。分别从两端找最早、最晚的可行子序列，
// 排程中也存在同类敌人时不把任一位置擅自指认为召唤。
pub(super) fn align(planned: &[&String], spawned: &[String]) -> Option<usize> {
    let mut left = Vec::with_capacity(planned.len());
    let mut scan = spawned.iter().enumerate();
    for &wanted in planned {
        left.push(scan.find(|(_, key)| *key == wanted)?.0);
    }
    let mut right = spawned.iter().enumerate().rev();
    let mut uncertain = 0;
    for (&wanted, lo) in planned.iter().zip(left).rev() {
        let hi = right.find(|(_, key)| *key == wanted)?.0;
        uncertain += usize::from(lo != hi);
    }
    Some(uncertain)
}

impl Reconciliation {
    pub fn compare(&mut self, plan: &Schedule, obs: &Observed) -> Option<Value> {
        if obs.summon_finishes.is_empty() {
            return None;
        }
        self.marked += 1;
        let mut report = json!({"marked_finishes":obs.summon_finishes,"balanced":false});
        let Some(counts) = obs.without_summons() else {
            return Some(report);
        };
        self.balanced += 1;
        report["balanced"] = true.into();
        report["other_spawns"] = json!(counts);
        let (Some(order), Some(slots)) = (&plan.order, &plan.slots) else {
            return Some(report);
        };
        self.schedule_available += 1;
        let n = counts.values().sum::<u64>() as usize;
        let planned = dispatch(slots)
            .into_iter()
            .take(n)
            .map(|i| &order[i])
            .collect::<Vec<_>>();
        let mut expected = Spawns::new();
        for &id in &planned {
            *expected.entry(id.clone()).or_default() += 1;
        }
        let matched = (counts == expected)
            .then(|| align(&planned, &obs.spawn_order))
            .flatten();
        self.prefix_possible += usize::from(matched.is_some());
        self.unique_alignment += usize::from(matched == Some(0));
        report["prefix_possible"] = matched.is_some().into();
        report["ambiguous_slots"] = json!(matched);
        report["same_count_as_full_schedule"] = (n == order.len()).into();
        Some(report)
    }
}
