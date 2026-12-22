mod grid;
mod hidden;
mod sky;
pub(super) mod sky_battle;

use dtnext_rules_core::prelude::*;
use super::runtime::{RunTxn, pending::PendingQueue};
use super::*;

pub(super) use hidden::{destination as hidden_destination, enter_rogue_2, enter_hidden, require_rogue_2_layout, leave as leave_hidden};
pub(super) use sky::{
    battle_rewards as sky_battle_rewards, change_ap as change_sky_ap,
    choice_condition as sky_choice_condition, ending_gate as is_sky_ending_gate, enter as enter_sky,
    entry_supported as sky_entry_supported, finish as finish_sky,
    is_zone as is_sky_zone, leave_if_exhausted as sky_leave_if_exhausted,
    leave_trial as leave_sky_trial, node_kind as sky_node_kind, origin_zone as sky_origin_zone, scene as sky_scene,
    record_trade as record_sky_trade, reveal_current_shops,
    trade_available as sky_trade_available, visit as visit_sky,
};

/// Portal chains in older column saves keep their return anchor in the trace.
/// Do not pick another node or regenerate an area when no recorded anchor exists.
pub(super) fn trace_origin(player: &Value, leaving: i64) -> Option<Value> {
    player.field_array("trace")?.iter().rev().find_map(|entry| {
        let origin = entry.field_i64("zone")?;
        let position = entry.get("position")?.as_object()?;
        (origin != leaving).then(|| json!({"zone":origin,"position":position}))
    })
}

fn leave_special(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
) -> RuleResult<bool> {
    let zone = player["cursor"]["zone"].i64_or_zero();
    if grid::leave(state, current, player, zone)? {
        return Ok(true);
    }
    if sky::leave(state, current, player, zone)? {
        return Ok(true);
    }
    hidden::leave(state, pkg, current, player, zone)
}

pub fn leave_special_zone(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult {
    RunTxn::apply(state, |candidate| leave_special_zone_inner(candidate, pkg, now))
}

fn leave_special_zone_inner(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult {
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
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
    RuleError::reject_if(!leave_special(state, pkg, &mut current, &mut player)?, "当前不在可离开的特殊区域")?;
    current["player"] = player.clone();
    if current["game"]["theme"].as_str() == Some("rogue_5") {
        let detail = pkg.rogue_detail("rogue_5").or_internal("界园内容包缺失")?;
        let advance = super::choice::advance_after_sky_return(
            state, pkg, now, &detail, &mut current, &mut player, "sky-return",
        )?;
        player["state"] = json!(advance.next_state);
        let mut pending = PendingQueue::default();
        pending.extend(advance.events);
        pending.install(&mut player);
    }
    state.save_part("player", player)?;
    state.save_changed(&current, "inventory", &inventory_before)?;
    state.save_present(&current, &["map", "module"])?;
    Ok(())
}

pub use grid::{
    empty_step as grid_empty_step, move_to as grid_move_to, read_step_zero as grid_read_step_zero,
    repair_duel_node, reveal_walkable_from_cursor,
};
pub(super) use grid::{
    complete_domain_node, enter as enter_grid, finish_duel_node, initialize_zone_dynamics,
    is_portal as in_grid_portal, is_wandering_resident, leave_if_exhausted as grid_leave_if_exhausted,
    portal_family_available, require_new_portal_layout, resolve_scene_node, resolve_target as grid_entry_target,
    settle_resident_victory, variation as utopia_variation, GridLanding,
};

pub fn grid_move_and_battle_start(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    route: &Value,
    stage_id: &str,
    squad: &Value,
    battle_id: &str,
) -> RuleResult<Vec<Value>> {
    let hunt = super::rogue_6_mechanics::hunt_waiting(state);
    let queued = state.get(&["rlv2", "current", "player", "pending"])
        .and_then(|pending| pending.pointer("/0/content/battle/state").and_then(Value::as_i64))
        == Some(0);
    if hunt || queued {
        let current = state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
        let node = cursor_node(&current).map(|cursor| cursor.index).or_internal("待战斗节点位置缺失")?;
        let same_node = route.as_array().is_some_and(|route|
            route.is_empty() || (route.len() == 1 && route[0].as_str() == Some(node.as_str())));
        RuleError::reject_if(!same_node, "待战斗事件不能移动至其它节点")?;
        return RunTxn::apply(state, |candidate| {
            if hunt {
                super::rogue_6_mechanics::start_hunt(candidate, now, stage_id, Some(battle_id))?;
                super::mercenary::record_squad(candidate, squad)?;
                super::rogue_6_battle::prepare(candidate, pkg, squad)?;
            } else {
                super::battle::start_queued_battle(candidate, pkg, now, stage_id, squad)?;
                let mut battle = crate::ext::ext_get(candidate, &["rlv2", "battle"])
                    .or_internal("待战斗事件缺少战斗状态")?;
                battle["battleId"] = json!(battle_id);
                crate::ext::ext_set(candidate, &["rlv2", "battle"], battle)?;
            }
            Ok(Vec::new())
        });
    }
    grid::move_and_battle_start(state, pkg, now, route, stage_id, squad, battle_id)
}
