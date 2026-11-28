use std::collections::BTreeSet;

use super::*;
use crate::arkodc::{entered, rewarding, ACTIVITY_ID};

const REWARD_TEMPLATE: &str = "ArkodcRewardGroupAtLeast";

pub(super) fn claim_open(state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
    rewarding(pkg, now) && entered(state)
}

pub(crate) fn refresh(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    topic_id: &str,
) -> Result<usize, RuleError> {
    if activity_id != ACTIVITY_ID || !claim_open(state, pkg, now) {
        return Ok(0);
    }
    let Some((group, missions)) = activity_missions(pkg, ACTIVITY_ID) else {
        return Ok(0);
    };
    if !group_unlocked(state, &group) {
        return Ok(0);
    }
    let mut touched = 0;
    for meta in &missions {
        if meta.template == REWARD_TEMPLATE && param_at(meta, 1) != topic_id {
            continue;
        }
        if refresh_mission(state, pkg, meta)? == Some(true) {
            touched += 1;
        }
    }
    Ok(touched)
}

pub(super) fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<Option<bool>, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(None);
    }
    let (target, value) = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => (1, evaluate_value(state, pkg, meta)),
        ("CompleteStageAct", "0") => {
            // 首开关卡独占这些 ID，通关次数包含代理连战中的每场成功结算。
            let count = param_at(meta, 1)
                .split('^')
                .filter_map(|stage| {
                    (stage_state(state, stage) >= 2)
                        .then(|| stage_complete_times(state, stage).max(0))
                })
                .fold(0_i64, i64::saturating_add);
            (target_of(meta), count)
        }
        (REWARD_TEMPLATE, "0") => {
            let Some(progress) = reward_progress(state, meta) else {
                return Ok(None);
            };
            progress
        }
        _ => return Ok(None),
    };
    if target <= 0 {
        return Ok(None);
    }
    set_node(state, meta, MISSION_STATE_ACTIVE, target, value).map(Some)
}

fn reward_progress(state: &mut PlayerState, meta: &MissionDef) -> Option<(i64, i64)> {
    let topic = param_at(meta, 1);
    let target = param_at(meta, 3).parse::<i64>().ok()?;
    let wanted: BTreeSet<_> = param_at(meta, 2)
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .collect();
    if topic.is_empty() || target <= 0 || target > wanted.len() as i64 {
        return None;
    }
    let collected = wanted
        .into_iter()
        .filter(|id| {
            state
                .get_i64(&["arkodc", "topics", topic, "rewards", id])
                .unwrap_or_default()
                > 0
        })
        .count() as i64;
    Some((target, collected))
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some((group, missions)) = activity_missions(pkg, ACTIVITY_ID) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(ACTIVITY_ID, claim, &group, &mut one)
        .iter()
        .filter(|id| seen.insert(*id))
    {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}
