mod grid;
mod hidden;
mod sky;
pub(super) mod sky_battle;

use super::*;

pub(super) use hidden::{destination as hidden_destination, enter_caerula, enter_hidden, leave as leave_hidden};
pub(super) use sky::{
    battle_rewards as sky_battle_rewards, change_ap as change_sky_ap,
    choice_condition as sky_choice_condition, ending_gate as is_sky_ending_gate, enter as enter_sky,
    finish as finish_sky, is_zone as is_sky_zone, leave_if_exhausted as sky_leave_if_exhausted,
    leave_trial as leave_sky_trial, node_kind as sky_node_kind, origin_zone as sky_origin_zone, scene as sky_scene,
    record_trade as record_sky_trade, scene_options as sky_scene_options,
    trade_available as sky_trade_available, visit as visit_sky,
};

pub(super) fn sky_entry_supported(choice: &str) -> bool {
    sky::entry_supported(choice)
}

pub(super) fn leave_special(
    state: &mut PlayerState,
    current: &mut Value,
    player: &mut Value,
) -> Result<bool, RuleError> {
    let zone = player
        .pointer("/cursor/zone")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if grid::leave(state, current, player, zone)? {
        return Ok(true);
    }
    if sky::leave(state, current, player, zone)? {
        return Ok(true);
    }
    if hidden::leave(state, current, player, zone)? {
        return Ok(true);
    }
    Ok(false)
}

pub fn leave_special_zone(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let mut candidate = state.fork();
    leave_special_zone_inner(&mut candidate, pkg, now)?;
    *state = candidate;
    Ok(())
}

fn leave_special_zone_inner(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    let mut player = current
        .get("player")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    let inventory_before = current.get("inventory").cloned();
    if current.pointer("/game/theme").and_then(Value::as_str) == Some("rogue_6")
        && player.get("pending").and_then(Value::as_array).is_some_and(|events| !events.is_empty())
    {
        return Err(RuleError::bad_request("请先完成黑潭当前节点"));
    }
    if current.pointer("/game/theme").and_then(Value::as_str) == Some("rogue_5")
        && (player["pending"].as_array().is_some_and(|events| !events.is_empty())
            || player["state"].as_str() != Some("WAIT_MOVE"))
    {
        return Err(RuleError::bad_request("请先完成岁兽残识当前节点"));
    }
    if !leave_special(state, &mut current, &mut player)? {
        return Err(RuleError::bad_request("当前不在可离开的特殊区域"));
    }
    player["state"] = json!("WAIT_MOVE");
    player["pending"] = json!([]);
    current["player"] = player.clone();
    if current.pointer("/game/theme").and_then(Value::as_str) == Some("rogue_5") {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, "rogue_5")
            .ok_or_else(|| RuleError::internal("界园内容包缺失"))?;
        let advance = super::choice::advance_after_sky_return(
            state, pkg, now, &detail, &mut current, &mut player, "sky-return",
        )?;
        player["state"] = json!(advance.next_state);
        player["pending"] = json!(advance.events);
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    if let Some(map) = current.get("map").cloned() {
        state.set_value(&["rlv2", "current", "map"], map)?;
    }
    if let Some(module) = current.get("module").cloned() {
        state.set_value(&["rlv2", "current", "module"], module)?;
    }
    Ok(())
}

pub(super) use grid::{initialize_zone_dynamics, settle_resident_victory, is_wandering_resident};
pub(crate) use grid::{repair_duel_node, reveal_walkable_from_cursor};

pub(super) use grid::{is_portal as in_grid_portal, leave_if_exhausted as grid_leave_if_exhausted};
pub(super) use grid::portal_family_available;
pub(super) use grid::{
    complete_domain_node, finish_duel_node, resolve_scene_node, variation as utopia_variation,
};

pub fn grid_move_to(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    route: &Value,
) -> Result<Vec<Value>, RuleError> {
    grid::move_to(state, pkg, now, route)
}

pub fn grid_move_and_battle_start(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    route: &Value,
    stage_id: &str,
    squad: &Value,
    battle_id: &str,
) -> Result<Vec<Value>, RuleError> {
    let hunt = super::blackstream_mechanics::hunt_waiting(state);
    let queued = state.get(&["rlv2", "current", "player", "pending"])
        .and_then(|pending| pending.pointer("/0/content/battle/state").and_then(Value::as_i64))
        == Some(0);
    if hunt || queued {
        let current = state.get(&["rlv2", "current"]).ok_or_else(|| RuleError::internal("对局状态缺失"))?;
        let (_, node, ..) = cursor_node_with_index(&current).ok_or_else(|| RuleError::internal("待战斗节点位置缺失"))?;
        let same_node = route.as_array().is_some_and(|route|
            route.is_empty() || (route.len() == 1 && route[0].as_str() == Some(node.as_str())));
        if !same_node { return Err(RuleError::bad_request("待战斗事件不能移动至其它节点")); }
        let mut candidate = state.fork();
        if hunt {
            super::blackstream_mechanics::start_hunt(&mut candidate, now, stage_id, Some(battle_id))?;
            super::mercenary::record_squad(&mut candidate, squad)?;
            super::blackstream_battle::prepare(&mut candidate, pkg, squad)?;
        } else {
            super::battle::start_queued_battle(&mut candidate, pkg, now, stage_id, squad)?;
            let mut battle = crate::ext::ext_get(&mut candidate, &["rlv2", "battle"])
                .ok_or_else(|| RuleError::internal("待战斗事件缺少战斗状态"))?;
            battle["battleId"] = json!(battle_id);
            crate::ext::ext_set(&mut candidate, &["rlv2", "battle"], battle)?;
        }
        *state = candidate;
        return Ok(Vec::new());
    }
    grid::move_and_battle_start(state, pkg, now, route, stage_id, squad, battle_id)
}

pub fn grid_empty_step(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<Vec<Value>, RuleError> {
    grid::empty_step(state, pkg, now)
}

pub fn grid_read_step_zero(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<Vec<Value>, RuleError> {
    grid::read_step_zero(state, pkg, now)
}

pub(super) fn grid_entry_target(detail: &Record<'_>, choice: &str) -> Option<(String, usize)> {
    grid::resolve_target(detail, choice)
}

pub(super) fn enter_grid(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
    zone: i64,
    now: i64,
) -> Result<(), RuleError> {
    grid::enter(state, pkg, detail, current, player, choice, zone, now)
}
