use dtnext_rules_core::prelude::*;
use super::*;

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
    let Some(edition) = crate::act13d5::edition_at(pkg, now, battle.is_none()) else {
        return Ok(0);
    };
    if !crate::act13d5::unlocked(state) {
        return Ok(0);
    }
    let Some(group) = activity_group(pkg, edition) else {
        return Ok(0);
    };
    if !group_unlocked(state, &group) {
        return Ok(0);
    }
    let mut touched = 0;
    for row in group_mission_rows(pkg, edition) {
        let Some(id) = row.str("Id") else {
            continue;
        };
        if group.mission_ids.iter().any(|mission_id| mission_id == id) {
            let meta = meta_from_record(pkg, id, &row, Some(ACTIVITY_MISSION_TYPE));
            touched += usize::from(update_act13d5_mission(state, pkg, &meta, battle)?);
        }
    }
    Ok(touched)
}

pub(crate) fn update_act13d5_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<&BattleMissionCtx>,
) -> RuleResult<bool> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = saved_value(state, meta);
    let stages = param_at(meta, 1);
    let battle = battle.filter(|ctx| stages.split('^').any(|id| id == ctx.stage_id));
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => saved.max(stage_progress(state, meta)),
        // 复刻继承关卡存档，场外活动专区从本期战报累计。
        ("CompleteStageAct", "1") => {
            let required = int_or(param_at(meta, 3), 2);
            let cleared = battle.is_some_and(|ctx| ctx.complete_state >= required);
            saved.saturating_add(i64::from(cleared))
        }
        ("EnemyKill", "0") => saved.saturating_add(battle.map_or(0, |ctx| ctx.kills)),
        _ => return Ok(false),
    };
    write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value.max(0))
}
