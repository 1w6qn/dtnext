use super::*;
use crate::act32side::{playing, rewarding, stage_belongs, unlocked, ID};

pub fn refresh_act32side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if rewarding(pkg, now) {
        update_board(state, pkg, None)?;
    }
    Ok(())
}

pub(crate) fn record_act32side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> Result<(), RuleError> {
    if matches!(rank, 2 | 3) && stage_belongs(stage) && playing(pkg, started_at) {
        update_board(state, pkg, Some(stage))?;
    }
    Ok(())
}

fn update_board(
    state: &mut PlayerState,
    pkg: &Package,
    cleared: Option<&str>,
) -> Result<(), RuleError> {
    if !unlocked(state) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(());
    };
    if !group_unlocked(state, &group) {
        return Ok(());
    }
    for meta in &missions {
        update_mission(state, pkg, meta, cleared)?;
    }
    if !state.contains(&["mission", "missionGroups", ID]) {
        state.set_i64(&["mission", "missionGroups", ID], 0)?;
    }
    complete_rewardless_activity_group(state, ID, &group)
}

pub(super) fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    cleared: Option<&str>,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value.max(0));
    let target = target_of(meta);
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => saved.max(evaluate_value(state, pkg, meta)),
        ("CompleteStageAct", "0") => {
            let stages = param_at(meta, 1).split('^');
            let increment =
                i64::from(cleared.is_some_and(|stage| stages.clone().any(|id| id == stage)));
            // 导入档可能只有任务累计或只有逐关通关次数，保留能恢复出的较高进度。
            let count = stages
                .map(|id| stage_complete_times(state, id).max(0))
                .fold(0, i64::saturating_add);
            saved.saturating_add(increment).max(count)
        }
        _ => return Ok(false),
    };
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

pub(super) fn confirm_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !rewarding(pkg, now) || !unlocked(state) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(ID, claim, &group, &mut one)
        .iter()
        .filter(|id| seen.insert(*id))
    {
        if let Some(meta) = missions.iter().find(|meta| &meta.id == id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}
