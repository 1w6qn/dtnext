use super::*;
use crate::act55side::{ID, MAIN_ENTRY, entered, rewarding, stage_open};

pub fn refresh_act55side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !rewarding(pkg, now) || !entered(state) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(());
    };
    if !group_unlocked(state, &group) {
        return Ok(());
    }
    for meta in &missions {
        refresh_mission(state, pkg, meta)?;
    }
    if !state.contains(&["mission", "missionGroups", ID]) {
        state.set_i64(&["mission", "missionGroups", ID], 0)?;
    }
    complete_rewardless_activity_group(state, ID, &group)
}

pub(crate) fn advance_act55side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    stage_id: &str,
) -> Result<(), RuleError> {
    if stage_id == MAIN_ENTRY || stage_open(pkg, stage_id, now) {
        refresh_act55side_missions(state, pkg, now)?;
    }
    Ok(())
}

fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }

    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => evaluate_value(state, pkg, meta),
        ("CompleteStageAct", "0") => param_at(meta, 1)
            .split('^')
            .map(|stage| stage_complete_times(state, stage))
            .fold(0_i64, i64::saturating_add),
        _ => return Ok(false),
    };
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value);
    set_node(
        state,
        meta,
        MISSION_STATE_ACTIVE,
        target_of(meta),
        saved.max(value),
    )
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !rewarding(pkg, now) || !entered(state) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(out);
    };
    if !group_unlocked(state, &group) {
        return Ok(out);
    }
    let mut one = [String::new()];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(ID, claim, &group, &mut one)
        .iter()
        .filter(|id| seen.insert(*id))
    {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            out.changed |= refresh_mission(state, pkg, meta)?;
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    if !out.reward_items.is_empty() {
        crate::medal_progress::settle_act55side_mission_medals(state, pkg, now)?;
    }
    Ok(out)
}
