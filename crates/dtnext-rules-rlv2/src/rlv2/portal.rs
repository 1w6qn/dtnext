use crate::rlv2::common::RunSection;
mod grid;
mod hidden;
mod sky;
pub(super) use sky::sky_battle;

use dtnext_rules_core::prelude::*;
use super::exploration::policy;
use super::*;

pub(super) use hidden::{enter_rogue_2, enter_hidden, require_rogue_2_layout, leave as leave_hidden};

pub(super) fn hidden_destination(theme: &str, choice: &str) -> Option<String> {
    (policy::for_theme(theme)?.portal.hidden_destination)(choice)
}
pub(super) use sky::{
    battle_rewards as sky_battle_rewards, change_ap as change_sky_ap,
    choice_condition as sky_choice_condition, ending_gate as is_sky_ending_gate, enter as enter_sky,
    entry_supported as sky_entry_supported, finish as finish_sky,
    is_zone as is_sky_zone, leave_if_exhausted as sky_leave_if_exhausted,
    leave_trial as leave_sky_trial, node_kind as sky_node_kind, origin_zone as sky_origin_zone, scene as sky_scene,
    record_trade as record_sky_trade, apply_sky_acquisition,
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
    if sky::leave(state, pkg, current, player, zone)? {
        return Ok(true);
    }
    hidden::leave(state, pkg, current, player, zone)
}

pub fn leave_special_zone(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|candidate, pkg, now| leave_special_zone_inner(candidate, pkg, now))
}

fn leave_special_zone_inner(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult {
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    let rules = current["game"]["theme"].as_str().and_then(policy::for_theme).map(|rules| &rules.portal);
    // 返回来源地图会消耗返回点，必须先保留当前节点尚未完成的选择。
    if player["state"] != "WAIT_MOVE"
        || player["pending"].as_array().is_some_and(|events| !events.is_empty())
    {
        return Err(RuleError::bad_request(rules.map_or("请先完成隐藏区域当前节点", |portal| portal.blocked_return)));
    }
    let inventory_before = current.get("inventory").cloned();
    RuleError::reject_if(!leave_special(state, pkg, &mut current, &mut player)?, "当前不在可离开的特殊区域")?;
    current["player"] = player.clone();
    if let Some(rules) = rules {
        (rules.after_special)(state, pkg, now, &mut current, &mut player)?;
    }
    state.save_part(RunSection::Player, player)?;
    state.save_changed(&current, RunSection::Inventory, &inventory_before)?;
    state.save_present(&current, &[RunSection::Map, RunSection::Module])?;
    Ok(())
}

pub use grid::{
    empty_step as grid_empty_step, move_to as grid_move_to, read_step_zero as grid_read_step_zero,
    repair_duel_node, reveal_walkable_from_cursor,
};
pub(super) use grid::{
    grid_quest_choice, grid_quest_choice_available,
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
    let hunt = common::require_theme(state).ok().as_deref().and_then(policy::for_theme)
        .and_then(|rules| rules.portal.hunt.as_ref()).filter(|hunt| (hunt.waiting)(state));
    let queued = state.get(&["rlv2", "current", "player", "pending"])
        .and_then(|pending| pending.pointer("/0/content/battle/state").and_then(Value::as_i64))
        == Some(0);
    if hunt.is_some() || queued {
        let current = state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
        let node = cursor_node(&current).map(|cursor| cursor.index).or_internal("待战斗节点位置缺失")?;
        let same_node = route.as_array().is_some_and(|route|
            route.is_empty() || (route.len() == 1 && route[0].as_str() == Some(node.as_str())));
        RuleError::reject_if(!same_node, "待战斗事件不能移动至其它节点")?;
        return crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|candidate, pkg, now| {
            if let Some(hunt) = hunt {
                (hunt.start)(candidate, pkg, now, stage_id, squad, battle_id)?;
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
