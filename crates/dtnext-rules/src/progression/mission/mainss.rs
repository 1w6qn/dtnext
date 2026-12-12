use super::*;
use crate::mainss;

pub(super) fn permanent_activity(pkg: &Package, meta: &MissionDef) -> Option<&'static str> {
    if meta.ty != "RETRO" {
        return None;
    }
    mainss::permanent_activity(pkg, &meta.mission_group)
}

struct PermanentGroup {
    activity: &'static str,
    id: &'static str,
    group: GroupDef,
    missions: Vec<MissionDef>,
}

struct PermanentGroups(Vec<PermanentGroup>);

impl PermanentGroups {
    fn load(pkg: &Package) -> Self {
        Self(mainss::permanent_groups().filter_map(|(activity, id)| {
            let group = load_group(pkg, id).filter(|group| group.ty == "RETRO")?;
            let missions = group.mission_ids.iter()
                .filter_map(|mission_id| meta_of(pkg, mission_id))
                .filter(|meta| meta.ty == "RETRO" && meta.mission_group == id)
                .collect();
            Some(PermanentGroup { activity, id, group, missions })
        }).collect())
    }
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
    let groups = pkg.cached_projection(|| PermanentGroups::load(pkg));
    let Some(entry) = groups.0.iter().find(|entry| entry.activity == id) else {
        return Ok(());
    };
    let path = ["mission", "missionGroups", entry.id];
    if state.get_i64(&path) == Some(1) || !group_unlocked(state, &entry.group) {
        return Ok(());
    }
    if !state.contains(&path) {
        state.set_i64(&path, 0)?;
    }
    for meta in &entry.missions {
        update_mission(state, pkg, meta, now)?;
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
    ensure_group_marker(state, id)?;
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
    {
        return Ok(false);
    }
    let row = state.object_row(&state_path(&meta.ty, &meta.id));
    if row.as_ref().and_then(|row| row.get_i64("state")) == Some(MISSION_STATE_CLAIMED) {
        return Ok(false);
    }
    let known = row.as_ref().and_then(|row| binary_progress(row, MISSION_STATE_ACTIVE));
    if !conditions_met(state, pkg, meta) {
        return Ok(false);
    }
    let saved = known.unwrap_or_else(|| saved_value(state, meta));
    let value = evaluate_value(state, pkg, meta);
    let target = target_of(meta);
    if target == 1 && known.is_some() && saved >= value {
        return Ok(false);
    }
    write_node(
        state,
        meta,
        MISSION_STATE_ACTIVE,
        target,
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
    if !mainss::rewarding(pkg, id, now) || !mainss::entered(state) {
        return Ok(MissionOutcome::default());
    }
    confirm_activity_ids(state, pkg, now, id, claim, DuplicateIds::Keep)
}
