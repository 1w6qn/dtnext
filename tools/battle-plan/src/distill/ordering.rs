use super::{Observed, Schedule};
use crate::Stage;
use serde::Serialize;
use serde_json::{Value, json};
use std::{cmp::Reverse, collections::BTreeMap};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct Slot {
    pub(super) wave: usize,
    pub(super) wave_tick: u32,
    pub(super) countdown_tick: u32,
    pub(super) event_tick: u32,
    pub(super) reservation_tick: u32,
    pub(super) fragment: usize,
    fragment_start_tick: u32,
    action: usize,
    ordinal: usize,
    track: usize,
}

pub(super) fn dispatch(slots: &[Slot]) -> Vec<usize> {
    let mut sequence = (0..slots.len()).collect::<Vec<_>>();
    sequence.sort_unstable_by_key(|&i| {
        (
            slots[i].wave,
            slots[i].reservation_tick,
            slots[i].event_tick,
            i,
        )
    });
    sequence
}

impl Slot {
    pub fn collect(stage: &Stage) -> Vec<Self> {
        stage
            .waves
            .iter()
            .enumerate()
            .flat_map(|(wave, w)| {
                w.spawns.iter().map(move |s| Self {
                    wave,
                    wave_tick: s.nominal_tick,
                    countdown_tick: s.countdown_tick,
                    event_tick: s.event_tick,
                    reservation_tick: s.reservation_tick,
                    fragment: s.fragment_index,
                    fragment_start_tick: s.fragment,
                    action: s.action_index,
                    ordinal: s.ordinal,
                    track: s.track,
                })
            })
            .collect()
    }

    fn group(self) -> (usize, u32) {
        (self.wave, self.wave_tick)
    }

    pub fn interval(slots: &[Self], i: usize) -> Option<(&'static str, u32)> {
        let (a, b) = (*slots.get(i)?, *slots.get(i + 1)?);
        if a.wave != b.wave {
            return None;
        }
        let planned = b.wave_tick.checked_sub(a.wave_tick)?;
        if planned == 0 {
            return Some(("same_plan_tick", 0));
        }
        if i > 0 && slots[i - 1].group() == a.group()
            || slots.get(i + 2).is_some_and(|s| s.group() == b.group())
        {
            return None;
        }
        let kind = if a.fragment != b.fragment {
            "between_fragments"
        } else if a.action == b.action {
            "repeat_action"
        } else {
            "within_fragment"
        };
        Some((kind, planned))
    }
}

fn difference(ids: &[String], slots: Option<&[Slot]>, seen: &[String], index: usize) -> Value {
    let target = &seen[index];
    let occurrence = seen[..index].iter().filter(|id| *id == target).count();
    let candidate = ids
        .iter()
        .enumerate()
        .filter(|(_, id)| *id == target)
        .nth(occurrence)
        .map(|(i, _)| i);
    let expected = slots.and_then(|s| s.get(index));
    let observed = slots.and_then(|s| candidate.and_then(|i| s.get(i)));
    let relation = match (expected, observed) {
        (Some(a), Some(b)) if a.group() == b.group() => "same_wave_tick",
        (Some(a), Some(b)) if a.wave == b.wave => "different_wave_tick",
        (Some(_), Some(_)) => "different_wave",
        _ if slots.is_none() => "ambiguous_schedule",
        _ => "outside_selected_schedule",
    };
    json!({"index":index,"expected":ids.get(index),"observed":target,"planned_slot":expected,
        "observed_occurrence":occurrence,"candidate_index":candidate,"candidate_slot":observed,"relation":relation})
}

fn group_conflict(ids: &[String], slots: &[Slot], seen: &[String], index: usize) -> Value {
    let mut result = difference(ids, Some(slots), seen, index);
    if let Some(slot) = slots.get(index) {
        let start = slots.partition_point(|s| s.group() < slot.group());
        let end = slots.partition_point(|s| s.group() <= slot.group());
        result["group_start"] = json!(start);
        result["planned_group"] = json!(super::spawns::count(&ids[start..end]));
        result["observed_group_slice"] =
            json!(super::spawns::count(&seen[start..end.min(seen.len())]));
    }
    result
}

const RULES: [&str; 6] = [
    "ordinal",
    "reverse_ordinal",
    "reverse_action_within_fragment",
    "track_then_ordinal",
    "enemy_id_then_ordinal",
    "fragment_partition",
];

#[derive(Default, Serialize)]
struct Fits {
    exact_prefixes: usize,
    informative_prefixes_matched: usize,
    informative_groups_matched: usize,
}

#[derive(Default, Serialize)]
pub(super) struct Ordering {
    by_class: BTreeMap<&'static str, usize>,
    random_by_class: BTreeMap<&'static str, usize>,
    conflicts_with_equal_counts: BTreeMap<String, usize>,
    compatible_prefixes: usize,
    informative_prefixes: usize,
    informative_groups: usize,
    partial_last_group: usize,
    hypotheses: BTreeMap<&'static str, Fits>,
}

#[derive(Default)]
struct Check {
    conflict: Option<usize>,
    informative: usize,
    partial: bool,
    mismatches: [usize; RULES.len()],
    missed_groups: [usize; RULES.len()],
}

impl Check {
    fn scan(ids: &[String], slots: &[Slot], seen: &[String]) -> Self {
        let mut check = Self::default();
        let mut start = 0;
        while start < seen.len() && start < ids.len() {
            let mut end = start + 1;
            while end < slots.len() && slots[end].group() == slots[start].group() {
                end += 1;
            }
            let stop = end.min(seen.len());
            check.partial = stop < end;
            if end == start + 1 {
                if seen[start] != ids[start] {
                    check.conflict = Some(start);
                    return check;
                }
                start = end;
                continue;
            }
            // 最后一批只观察到一部分时，未见成员也可能排在这批的后面。
            let mut left = BTreeMap::new();
            for id in &ids[start..end] {
                *left.entry(id).or_insert(0usize) += 1;
            }
            for (offset, id) in seen[start..stop].iter().enumerate() {
                if let Some(n) = left.get_mut(id).filter(|n| **n > 0) {
                    *n -= 1;
                } else {
                    check.conflict = Some(start + offset);
                    return check;
                }
            }
            if left.len() > 1 {
                check.informative += usize::from(!check.partial);
                for (rule, name) in RULES.iter().enumerate() {
                    let mut indices: Vec<_> = (start..end).collect();
                    match *name {
                        "ordinal" => {}
                        "reverse_ordinal" => indices.reverse(),
                        "reverse_action_within_fragment" => {
                            indices.sort_by_key(|&i| (slots[i].fragment, Reverse(slots[i].action)))
                        }
                        "fragment_partition" => indices.sort_by_key(|&i| slots[i].reservation_tick),
                        "track_then_ordinal" => indices.sort_by_key(|&i| slots[i].track),
                        "enemy_id_then_ordinal" => indices.sort_by(|&i, &j| ids[i].cmp(&ids[j])),
                        _ => unreachable!(),
                    }
                    if indices
                        .iter()
                        .zip(&seen[start..stop])
                        .any(|(&i, id)| &ids[i] != id)
                    {
                        check.mismatches[rule] += 1;
                        check.missed_groups[rule] += usize::from(!check.partial);
                    }
                }
            }
            start = end;
        }
        if seen.len() > ids.len() {
            check.conflict = Some(ids.len());
        }
        check
    }
}

impl Ordering {
    pub fn add(
        &mut self,
        plan: &Schedule,
        obs: &Observed,
        ids: &[String],
        common: usize,
        counts_equal: bool,
    ) -> (Option<Value>, Value, bool) {
        let seen = &obs.spawn_order;
        let slots = plan.slots.as_deref();
        let first = (common != seen.len()).then(|| difference(ids, slots, seen, common));
        let mut conflict = None;
        let mut matching = Vec::new();
        let mut cut = None;
        let class = if let Some(slots) = slots {
            let check = Check::scan(ids, slots, seen);
            if let Some(index) = check.conflict {
                let detail = group_conflict(ids, slots, seen, index);
                if counts_equal && let Some(relation) = detail["relation"].as_str() {
                    *self
                        .conflicts_with_equal_counts
                        .entry(relation.into())
                        .or_default() += 1;
                }
                conflict = Some(detail);
                if counts_equal {
                    "cross_frame_or_wave_conflict"
                } else {
                    "count_difference"
                }
            } else {
                self.compatible_prefixes += 1;
                self.informative_groups += check.informative;
                self.informative_prefixes += usize::from(check.informative > 0);
                self.partial_last_group += usize::from(check.partial);
                cut = Some(check.partial);
                for (i, name) in RULES.into_iter().enumerate() {
                    let fits = self.hypotheses.entry(name).or_default();
                    fits.informative_groups_matched += check.informative - check.missed_groups[i];
                    if check.mismatches[i] == 0 {
                        fits.exact_prefixes += 1;
                        fits.informative_prefixes_matched += usize::from(check.informative > 0);
                        matching.push(name);
                    }
                }
                if first.is_some() {
                    "same_frame_permutation"
                } else {
                    "same_order"
                }
            }
        } else {
            "ambiguous_schedule"
        };
        *self.by_class.entry(class).or_default() += 1;
        if plan.random {
            *self.random_by_class.entry(class).or_default() += 1;
        }
        (
            first,
            json!({"class":class,"first_group_conflict":conflict,
            "partial_last_group":cut,"matching_hypotheses":matching}),
            slots.is_some() && conflict.is_none(),
        )
    }
}

pub(super) fn select(training: &Ordering, holdout: &Ordering) -> Value {
    let selected = RULES
        .iter()
        .enumerate()
        .filter_map(|(i, name)| {
            let fit = training.hypotheses.get(name)?;
            (training.informative_groups > 0).then_some((
                (
                    fit.informative_groups_matched,
                    fit.informative_prefixes_matched,
                    Reverse(i),
                ),
                *name,
            ))
        })
        .max()
        .map(|(_, name)| name);
    json!({"selected_on_training":selected,"tie_priority":RULES,
        "training":selected.and_then(|n| training.hypotheses.get(n)),
        "holdout":selected.and_then(|n| holdout.hypotheses.get(n))})
}
