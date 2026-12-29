use dtnext_rules_core::prelude::*;
use crate::activities::missions::*;

pub(crate) fn refresh_act13d5_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> RuleResult<usize> {
    update_act13d5_missions(state, pkg, now, None)
}

pub(crate) fn update_act13d5_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    battle: Option<&BattleMissionCtx>,
) -> RuleResult<usize> {
    let edition = some_or!(crate::act13d5::edition_at(pkg, now, battle.is_none()), return Ok(0));
    if !crate::act13d5::unlocked(state) {
        return Ok(0);
    }
    let mut touched = 0;
    for meta in &unlocked_missions(state, pkg, edition) {
        touched += usize::from(update_act13d5_mission(state, pkg, meta, battle)?);
    }
    Ok(touched)
}

pub(crate) fn update_act13d5_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<&BattleMissionCtx>,
) -> RuleResult<bool> {
    if !mission_active(state, pkg, meta) {
        return Ok(false);
    }
    let saved = saved_value(state, meta);
    let value = if meta.template == "EnemyKill" && param_at(meta, 0) == "0" {
        let matching = battle.filter(|ctx| stage::clear::stage_matches(meta, &ctx.stage_id));
        saved.saturating_add(matching.map_or(0, |ctx| ctx.total_kills()))
    } else {
        let clear = battle.map(|ctx| (ctx.stage_id.as_str(), ctx.complete_state, ctx.runs()));
        some_or!(edition_progress(state, meta, saved, clear), return Ok(false))
    };
    set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)
}
