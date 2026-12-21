use dtnext_rules_core::prelude::*;
use super::*;
use crate::act45side::{active, entered, stage_belongs, ID};

pub fn refresh_act45side_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if !active(pkg, now, true) || !entered(state) {
        return Ok(());
    }
    for meta in &unlocked_missions(state, pkg, ID) {
        update(state, pkg, meta)?;
    }
    Ok(())
}

pub(crate) fn record_act45side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> RuleResult {
    if matches!(rank, 2 | 3) && stage_belongs(stage) && active(pkg, started_at, false) {
        refresh_act45side_missions(state, pkg, started_at)?;
    }
    Ok(())
}

pub(crate) fn update(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> RuleResult<bool> {
    if !mission_active(state, pkg, meta) {
        return Ok(false);
    }
    let target = target_of(meta);
    if target <= 0 {
        return Ok(false);
    }
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => stage_progress(state, meta),
        // 活动只有一期，任务关卡清单中的成功场次可从关卡存档重建。
        ("CompleteStageAct", "0") => stage_completions(state, meta),
        _ => return Ok(false),
    };
    let saved = saved_value(state, meta);
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value.max(saved))
}

pub(crate) fn claim_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> bool {
    active(pkg, now, true) && entered(state)
}
