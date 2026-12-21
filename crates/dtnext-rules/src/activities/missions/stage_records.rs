use dtnext_rules_core::prelude::*;
use super::*;

use crate::{act32side, act36side, act54side, act55side};

pub fn refresh_act32side_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if act32side::rewarding(pkg, now) && act32side::unlocked(state) {
        cumulative_group(state, pkg, act32side::ID, None)?;
    }
    Ok(())
}

pub(crate) fn refresh_act36side_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if act36side::rewarding(pkg, now) && act36side::entered(state) {
        cumulative_group(state, pkg, act36side::ID, None)?;
    }
    Ok(())
}

pub(crate) fn record_clear(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> RuleResult {
    if !matches!(rank, 2 | 3) {
        return Ok(());
    }
    let id = if act32side::stage_belongs(stage) && act32side::playing(pkg, started_at) && act32side::unlocked(state) {
        act32side::ID
    } else if act36side::is_stage(stage) && act36side::playing(pkg, started_at) && act36side::entered(state) {
        act36side::ID
    } else {
        return Ok(());
    };
    cumulative_group(state, pkg, id, Some(stage))
}

fn cumulative_group(state: &mut PlayerState, pkg: &Package, id: &str, cleared: Option<&str>) -> RuleResult {
    refresh_group(state, pkg, id, |state, pkg, meta| update_cumulative(state, pkg, meta, cleared))
}

pub(crate) fn refresh_act54side_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if act54side::rewarding(pkg, now) && act54side::entered(state) {
        refresh_group(state, pkg, act54side::ID, refresh_capped)?;
    }
    Ok(())
}

pub fn refresh_act55side_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if act55side::rewarding(pkg, now) && act55side::entered(state) {
        refresh_group(state, pkg, act55side::ID, refresh_capped)?;
    }
    Ok(())
}

pub(crate) fn advance_act55side_missions(
    state: &mut PlayerState, pkg: &Package, now: i64, stage: &str,
) -> RuleResult {
    if stage == act55side::MAIN_ENTRY || act55side::stage_open(pkg, stage, now) {
        refresh_act55side_missions(state, pkg, now)?;
    }
    Ok(())
}

fn refresh_group(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    update: impl Fn(&mut PlayerState, &Package, &MissionDef) -> RuleResult<bool>,
) -> RuleResult {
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
) -> RuleResult<bool> {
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
) -> RuleResult<bool> {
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
