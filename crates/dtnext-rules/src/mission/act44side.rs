use super::*;
use crate::act44side::MAIN_ENTRY;

const ORIGINAL: &str = "act44side";
pub(super) const RERUN: &str = "act44sre";

pub(super) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

pub(super) fn entry_unlocked(state: &mut PlayerState) -> bool {
    stage_state(state, MAIN_ENTRY) >= 2
}

pub fn refresh_informant(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(edition) = crate::act44side::edition_at(pkg, now, true) else {
        return Ok(());
    };
    if !entry_unlocked(state) {
        return Ok(());
    }
    if let Some((_, missions)) = activity_missions(pkg, edition) {
        for meta in missions {
            refresh_mission(state, pkg, &meta)?;
        }
    }
    Ok(())
}

pub(super) fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let mut value = saved_value(state, meta);
    // 首开的指定关任务读关卡星级。复刻继承关卡，但指定关任务和累计场次数均需重新作战。
    if meta.mission_group == ORIGINAL && meta.template == "CompleteAnyStage" {
        value = value.max(evaluate_value(state, pkg, meta));
    }
    write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)
}

pub(crate) fn record_informant_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage_id: &str,
    rank: i64,
) -> Result<(), RuleError> {
    if rank < 2 || !crate::act44side::stage_belongs(stage_id) || !entry_unlocked(state) {
        return Ok(());
    }
    let Some(edition) = crate::act44side::edition_at(pkg, started_at, false) else {
        return Ok(());
    };
    let Some((_, missions)) = activity_missions(pkg, edition) else {
        return Ok(());
    };
    for meta in missions {
        if !param_at(&meta, 1).split('^').any(|id| id == stage_id)
            || state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == MISSION_STATE_CLAIMED
            || !conditions_met(state, pkg, &meta)
        {
            continue;
        }
        let value = saved_value(state, &meta);
        let value = match (meta.template.as_str(), param_at(&meta, 0)) {
            ("CompleteAnyStage", "0") if rank >= int_or(param_at(&meta, 2), 2) => value.max(1),
            ("CompleteStageAct", "0") => value.saturating_add(1),
            ("CompleteStageAct", "1") if rank >= int_or(param_at(&meta, 3), 2) => {
                value.saturating_add(1)
            }
            _ => continue,
        };
        write_node(state, &meta, MISSION_STATE_ACTIVE, target_of(&meta), value)?;
    }
    Ok(())
}

fn saved_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value.max(0))
}

pub(super) fn rerun_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<Vec<RewardBundle>, RuleError> {
    let mut rewards = Vec::new();
    for reward in &meta.rewards {
        if reward.item_type == "FURN" {
            rewards.extend(crate::act44side::replicate_reward(
                state, pkg, RERUN, reward,
            )?);
        } else {
            rewards.push(reward.clone());
        }
    }
    Ok(rewards)
}

pub(super) fn confirm_informant_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !entry_unlocked(state) || crate::act44side::edition_at(pkg, now, true) != Some(activity_id) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new(); 1];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(activity_id, claim, &group, &mut one)
        .iter()
        .filter(|id| seen.insert(*id))
    {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}
