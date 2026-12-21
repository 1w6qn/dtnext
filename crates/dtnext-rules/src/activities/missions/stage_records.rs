use super::*;

pub(super) fn refresh_group(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    update: impl Fn(&mut PlayerState, &Package, &MissionDef) -> Result<bool, RuleError>,
) -> Result<(), RuleError> {
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(());
    };
    if !group_unlocked(state, &group) {
        return Ok(());
    }
    for meta in &missions {
        update(state, pkg, meta)?;
    }
    if matches!(id, crate::act32side::ID | crate::act55side::ID) {
        ensure_group_marker(state, id)?;
        complete_rewardless_activity_group(state, id, &group)?;
    }
    Ok(())
}

fn active(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
    state_of(state, &meta.ty, &meta.id) != MISSION_STATE_CLAIMED && conditions_met(state, pkg, meta)
}

pub(crate) fn update_cumulative(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    cleared: Option<&str>,
) -> Result<bool, RuleError> {
    if !active(state, pkg, meta) {
        return Ok(false);
    }
    let saved = saved_value(state, meta).max(0);
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => saved.max(stage_progress(state, meta)),
        ("CompleteStageAct", "0") => {
            let stages = param_at(meta, 1).split('^');
            let increment = i64::from(cleared.is_some_and(|stage| stages.clone().any(|id| id == stage)));
            // 导入档可能只有任务累计或只有逐关通关次数，保留能恢复出的较高进度。
            let recorded = stages
                .map(|id| stage_complete_times(state, id).max(0))
                .fold(0, i64::saturating_add);
            saved.saturating_add(increment).max(recorded)
        }
        _ => return Ok(false),
    };
    write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)
}

pub(crate) fn refresh_capped(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if !active(state, pkg, meta) {
        return Ok(false);
    }
    let recorded = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => stage_progress(state, meta),
        ("CompleteStageAct", "0") => param_at(meta, 1)
            .split('^')
            .map(|stage| stage_complete_times(state, stage))
            .fold(0, i64::saturating_add),
        _ => return Ok(false),
    };
    let value = saved_value(state, meta).max(recorded);
    set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)
}
