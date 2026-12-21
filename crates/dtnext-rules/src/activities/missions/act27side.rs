use dtnext_rules_core::prelude::*;
use super::*;
use crate::act27side::event;

pub(crate) fn refresh_act27side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    now: i64,
) -> RuleResult {
    if event::edition(pkg, now, true) != Some(id) || !event::entered(state) {
        return Ok(());
    }
    stage_records::refresh_rewarding(state, pkg, now, id, |state, meta| update(state, pkg, meta, None))
}

pub(crate) struct Act27sideBattle<'a> {
    pub stage: &'a str,
    pub rank: i64,
    pub enemy_stats: &'a Value,
    pub extra_info: &'a Value,
}

pub(crate) fn record_act27side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    battle: &Act27sideBattle<'_>,
) -> RuleResult {
    for meta in &unlocked_missions(state, pkg, id) {
        update(state, pkg, meta, Some(battle))?;
    }
    Ok(())
}

pub(crate) fn update(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<&Act27sideBattle<'_>>,
) -> RuleResult<bool> {
    if !mission_active(state, pkg, meta) {
        return Ok(false);
    }
    let saved = saved_value(state, meta);
    let param = |index| param_at(meta, index);
    let (target, value) = match (meta.template.as_str(), param(0)) {
        ("CompleteAnyStage", "0") => (1, saved.max(stage_progress(state, meta))),
        ("CompleteStageAct", "0" | "1") => {
            let rank = if param(0) == "0" {
                2
            } else {
                int_or(param(3), 2)
            };
            let passed = battle.is_some_and(|battle| {
                battle.rank >= rank && param(1).split('^').any(|stage| stage == battle.stage)
            });
            (target_of(meta), saved.saturating_add(i64::from(passed)))
        }
        ("CompleteStageCondition", "8") => {
            let reached = battle.is_some_and(|battle| {
                stage_records::battle_threshold(meta, battle.stage, battle.rank, battle.extra_info, battle.enemy_stats)
            });
            (1, saved.max(i64::from(reached)))
        }
        _ => return Ok(false),
    };
    if target <= 0 {
        return Ok(false);
    }
    set_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}
