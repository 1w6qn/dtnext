use dtnext_rules_core::prelude::*;
use crate::activities::missions::*;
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
    stage::records::refresh_rewarding(state, pkg, now, id, |state, meta| update(state, pkg, meta, None))
}

pub(crate) struct Act27sideBattle<'a> {
    pub stage: &'a str,
    pub rank: i64,
    pub runs: i64,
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
    let value = if meta.template == "CompleteStageCondition" && param_at(meta, 0) == "8" {
        let reached = battle.is_some_and(|battle| {
            stage::records::battle_threshold(meta, battle.stage, battle.rank, battle.extra_info, battle.enemy_stats)
        });
        saved.max(i64::from(reached))
    } else {
        let clear = battle.map(|battle| (battle.stage, battle.rank, battle.runs));
        some_or!(edition_progress(state, meta, saved, clear), return Ok(false))
    };
    set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)
}
