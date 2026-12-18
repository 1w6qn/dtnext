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
    ensure_group_marker(state, ID)?;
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

pub(crate) fn refresh_mission(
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
        ("CompleteAnyStage", "0") => stage_progress(state, meta),
        ("CompleteStageAct", "0") => param_at(meta, 1)
            .split('^')
            .map(|stage| stage_complete_times(state, stage))
            .fold(0_i64, i64::saturating_add),
        _ => return Ok(false),
    };
    let saved = saved_value(state, meta);
    set_node(
        state,
        meta,
        MISSION_STATE_ACTIVE,
        target_of(meta),
        saved.max(value),
    )
}
