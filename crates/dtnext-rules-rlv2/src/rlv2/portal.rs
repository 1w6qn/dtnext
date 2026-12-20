mod grid;
mod hidden;
mod sky;
pub(super) mod sky_battle;

use super::*;

pub(super) use hidden::{destination as hidden_destination, enter_caerula, enter_hidden, leave as leave_hidden};
pub(super) use sky::{
    battle_rewards as sky_battle_rewards, change_ap as change_sky_ap,
    choice_condition as sky_choice_condition, ending_gate as is_sky_ending_gate, enter as enter_sky,
    entry_supported as sky_entry_supported, finish as finish_sky,
    is_zone as is_sky_zone, leave_if_exhausted as sky_leave_if_exhausted,
    leave_trial as leave_sky_trial, node_kind as sky_node_kind, origin_zone as sky_origin_zone, scene as sky_scene,
    record_trade as record_sky_trade, reveal_current_shops, scene_options as sky_scene_options,
    trade_available as sky_trade_available, visit as visit_sky,
};

fn leave_special(
    state: &mut PlayerState,
    pkg: &Package,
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
    hidden::leave(state, pkg, current, player, zone)
}

pub fn leave_special_zone(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> Result<(), RuleError> {
    let mut candidate = state.fork();
    leave_special_zone_inner(&mut candidate, pkg, now)?;
    *state = candidate;
    Ok(())
}

fn leave_special_zone_inner(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> Result<(), RuleError> {
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    let mut player = current
        .get("player")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    // 返回来源地图会消耗返回点，必须先保留当前节点尚未完成的选择。
    if player["state"] != "WAIT_MOVE"
        || player["pending"].as_array().is_some_and(|events| !events.is_empty())
    {
        return Err(RuleError::bad_request(match current["game"]["theme"].as_str() {
            Some("rogue_6") => "请先完成黑潭当前节点",
            Some("rogue_5") => "请先完成岁兽残识当前节点",
            _ => "请先完成特殊区域当前节点",
        }));
    }
    let inventory_before = current.get("inventory").cloned();
    if !leave_special(state, pkg, &mut current, &mut player)? {
        return Err(RuleError::bad_request("当前不在可离开的特殊区域"));
    }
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

pub use grid::{
    empty_step as grid_empty_step, move_to as grid_move_to, read_step_zero as grid_read_step_zero,
    repair_duel_node, reveal_walkable_from_cursor,
};
pub(super) use grid::{
    complete_domain_node, enter as enter_grid, finish_duel_node, initialize_zone_dynamics,
    is_portal as in_grid_portal, is_wandering_resident, leave_if_exhausted as grid_leave_if_exhausted,
    portal_family_available, resolve_scene_node, resolve_target as grid_entry_target,
    settle_resident_victory, variation as utopia_variation,
};

pub fn grid_move_and_battle_start(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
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
        let node = cursor_node(&current).map(|cursor| cursor.index)
            .ok_or_else(|| RuleError::internal("待战斗节点位置缺失"))?;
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
