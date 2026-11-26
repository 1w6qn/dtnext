use super::*;
use crate::mainss;

pub(super) fn permanent_activity(pkg: &Package, meta: &MissionDef) -> Option<&'static str> {
    if meta.ty != "RETRO" {
        return None;
    }
    mainss::permanent_activity(pkg, &meta.mission_group)
}

pub(crate) fn refresh_mainss_permanent_missions(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    if !mainss::permanent_missions_open(state, pkg, id, now) {
        return Ok(());
    }
    let Some(group_id) = mainss::permanent_group(id) else {
        return Ok(());
    };
    let Some(group) = load_group(pkg, group_id).filter(|group| group.ty == "RETRO") else {
        return Ok(());
    };
    let path = ["mission", "missionGroups", group_id];
    if state.get_i64(&path) == Some(1) || !group_unlocked(state, &group) {
        return Ok(());
    }
    if !state.contains(&path) {
        state.set_i64(&path, 0)?;
    }
    for mission_id in group.mission_ids {
        if let Some(meta) = meta_of(pkg, &mission_id)
            .filter(|meta| meta.ty == "RETRO" && meta.mission_group == group_id)
        {
            update_mission(state, pkg, &meta, now)?;
        }
    }
    Ok(())
}

pub(super) fn prepare_permanent_claim(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    activity_id: &str,
    now: i64,
    out: &mut MissionOutcome,
) -> Result<bool, RuleError> {
    let open = mainss::permanent_missions_open(state, pkg, activity_id, now);
    let redemption = mainss::rewarding(pkg, activity_id, now) && mainss::entered(state);
    if (!open && !redemption)
        || state.get_i64(&["mission", "missionGroups", &meta.mission_group]) == Some(1)
        || !load_group(pkg, &meta.mission_group).is_some_and(|group| {
            group.ty == "RETRO" && group.mission_ids.iter().any(|id| id == &meta.id)
        })
    {
        return Ok(false);
    }
    if open {
        out.changed |= update_mission(state, pkg, meta, now)?;
    }
    // 常驻入口重锁后，已达成任务仍可在活动兑换期领取。
    Ok(state_of(state, &meta.ty, &meta.id) == MISSION_STATE_ACTIVE && progress_full(state, meta))
}

pub fn refresh_mainss_missions(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    update_missions(state, pkg, id, now, None)
}

pub(crate) fn advance_mainss_missions(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    stage_id: &str,
    started_at: i64,
) -> Result<(), RuleError> {
    update_missions(state, pkg, id, started_at, Some(stage_id))
}

fn update_missions(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    counted_at: i64,
    stage_id: Option<&str>,
) -> Result<(), RuleError> {
    if !mainss::playing(pkg, id, counted_at) || !mainss::entered(state) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(());
    };
    if state.get_i64(&["mission", "missionGroups", id]) == Some(1) || !group_unlocked(state, &group)
    {
        return Ok(());
    }
    if !state.contains(&["mission", "missionGroups", id]) {
        state.set_i64(&["mission", "missionGroups", id], 0)?;
    }
    for meta in &missions {
        if stage_id.is_none_or(|stage| param_at(meta, 1).split('^').any(|id| id == stage)) {
            update_mission(state, pkg, meta, counted_at)?;
        }
    }
    complete_rewardless_activity_group(state, id, &group)
}

pub(super) fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    counted_at: i64,
) -> Result<bool, RuleError> {
    if meta.template != "CompleteAnyStage"
        || param_at(meta, 0) != "0"
        || (meta.count_end_ts >= 0 && counted_at > meta.count_end_ts)
        || state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value);
    let value = evaluate_value(state, pkg, meta);
    write_node(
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
    id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !mainss::rewarding(pkg, id, now) || !mainss::entered(state) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    for mission_id in activity_claim_ids(id, claim, &group, &mut one) {
        if let Some(meta) = missions.iter().find(|meta| &meta.id == mission_id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}
