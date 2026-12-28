use dtnext_rules_core::prelude::*;
use dtnext_rules_core::battle_stats::{self, Distinct};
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
    if stage == crate::MAIN_ENTRY || act55side::stage_open(pkg, stage, now) {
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
    let (group, missions) = some_or!(activity_missions(pkg, id), return Ok(()));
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

fn recorded_progress(
    state: &mut PlayerState,
    meta: &MissionDef,
    count: fn(&mut PlayerState, &str) -> i64,
) -> Option<i64> {
    match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => Some(stage_progress(state, meta)),
        ("CompleteStageAct", "0") => Some(param_at(meta, 1)
            .split('^')
            .map(|stage| count(state, stage))
            .fold(0, i64::saturating_add)),
        _ => None,
    }
}

pub(in crate::activities) fn cleared_progress(state: &mut PlayerState, meta: &MissionDef) -> Option<i64> {
    recorded_progress(state, meta, |state, stage| {
        if stage_cleared(state, stage) { stage_complete_times(state, stage).max(0) } else { 0 }
    })
}

pub(crate) fn update_cumulative(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    cleared: Option<&str>,
) -> RuleResult<bool> {
    if !mission_active(state, pkg, meta) {
        return Ok(false);
    }
    let saved = saved_value(state, meta).max(0);
    let Some(recorded) = recorded_progress(state, meta, |state, id| stage_complete_times(state, id).max(0)) else {
        return Ok(false);
    };
    // 导入档可能只有任务累计或只有逐关通关次数，保留能恢复出的较高进度。
    let increment = meta.template == "CompleteStageAct"
        && cleared.is_some_and(|stage| stage_clear::stage_matches(meta, stage));
    let value = saved.saturating_add(i64::from(increment)).max(recorded);
    write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)
}

pub(crate) fn refresh_capped(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> RuleResult<bool> {
    if !mission_active(state, pkg, meta) {
        return Ok(false);
    }
    let recorded = some_or!(recorded_progress(state, meta, stage_complete_times), return Ok(false));
    let value = saved_value(state, meta).max(recorded);
    set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)
}

// 复刻继承关卡星级，CompleteStageAct 只使用本期战报。
pub(in crate::activities) enum EditionClears {
    RankOnce,
    CountRanked,
    CountAll,
}

impl EditionClears {
    pub fn progress(
        self,
        state: &mut PlayerState,
        meta: &MissionDef,
        saved: i64,
        battle: Option<(&str, i64)>,
    ) -> Option<i64> {
        let battle = battle.filter(|(stage, _)| stage_clear::stage_matches(meta, stage));
        let passed = |fallback| battle.is_some_and(|(_, rank)| stage_clear::meets_rank(meta, rank, fallback));
        match (meta.template.as_str(), param_at(meta, 0), self) {
            ("CompleteAnyStage", "0", _) => Some(saved.max(stage_progress(state, meta))),
            ("CompleteStageAct", "0", Self::RankOnce) => Some(saved.saturating_add(i64::from(battle.is_some()))),
            ("CompleteStageAct", "1", Self::RankOnce) => Some(saved.max(i64::from(passed(None)))),
            ("CompleteStageAct", "1", _) | ("CompleteStageAct", "0", Self::CountAll) => {
                Some(saved.saturating_add(i64::from(passed(Some(2)))))
            }
            _ => None,
        }
    }
}

pub(in crate::activities) fn battle_threshold(
    meta: &MissionDef,
    stage: &str,
    rank: i64,
    extra: &Value,
    enemies: &Value,
) -> bool {
    let param = |i| param_at(meta, i);
    if !param(2).split('^').any(|id| id == stage)
        || !param(1).parse::<i64>().is_ok_and(|gate| rank >= gate)
    {
        return false;
    }
    let limit = |i| param(i).parse::<i64>().ok();
    match (meta.template.as_str(), param(0)) {
        ("CompleteStageCondition", "8" | "9")
        | ("CompleteStageSimpleAtLeastId" | "CompleteStageSimpleAtMostId", "0") => {
            let at_least = param(0) == "8" || meta.template == "CompleteStageSimpleAtLeastId";
            event_threshold(extra, enemies, param(3), param(4), param(5), at_least)
        }
        ("CompleteStageCondition", "10" | "11") => {
            battle_stats::extra_total(extra, param(3)).zip(limit(4))
                .is_some_and(|(n, target)| if param(0) == "10" { n >= target } else { n <= target })
        }
        ("CompleteStageCondition", "14") => {
            battle_stats::distinct_count(extra, param(4), Distinct::Detail)
                .zip(limit(3)).is_some_and(|(n, need)| n >= need)
        }
        ("CompleteStageCondition", "15") => {
            battle_stats::distinct_count(extra, param(4), Distinct::Operator)
                .zip(limit(3)).is_some_and(|(n, max)| n <= max)
        }
        _ => false,
    }
}

pub(in crate::activities) fn event_threshold(
    extra: &Value, enemies: &Value, targets: &str, event: &str, limit: &str, at_least: bool,
) -> bool {
    let Ok(limit) = limit.parse::<i64>() else { return false };
    let count = targets.split('^').try_fold(0i64, |sum, unit| {
        let rows = if unit.starts_with("enemy_") { enemies } else { &Value::Null };
        let n = battle_stats::event_count(extra, rows, unit, event)?;
        // NL-5 与 NL-S-5 要求同时击败两个指定目标。
        (!at_least || n > 0).then(|| sum.saturating_add(n))
    });
    count.is_some_and(|n| if at_least { n >= limit } else { n <= limit })
}

pub(in crate::activities) fn refresh_rewarding(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
    update: impl Fn(&mut PlayerState, &MissionDef) -> RuleResult<bool>,
) -> RuleResult {
    let (group, missions) = some_or!(activity_missions(pkg, id), return Ok(()));
    for meta in &missions {
        if activity_reward_window_open(state, pkg, now, meta, &group) {
            update(state, meta)?;
        }
    }
    Ok(())
}
