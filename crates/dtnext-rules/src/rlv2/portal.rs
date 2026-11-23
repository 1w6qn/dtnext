mod grid;
mod hidden;
mod sky;

use super::*;

pub(super) use hidden::{destination as hidden_destination, enter_hidden, leave as leave_hidden};
pub(super) use sky::{enter as enter_sky, finish as finish_sky, visit as visit_sky};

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
    if sky::leave(current, player, zone)? {
        return Ok(true);
    }
    if hidden::leave(state, current, player, zone)? {
        return Ok(true);
    }
    Ok(false)
}

pub fn leave_special_zone(state: &mut PlayerState) -> Result<(), RuleError> {
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    let mut player = current
        .get("player")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    if !leave_special(state, &mut current, &mut player)? {
        return Err(RuleError::bad_request("当前不在可离开的特殊区域"));
    }
    player["state"] = json!("WAIT_MOVE");
    player["pending"] = json!([]);
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    if let Some(map) = current.get("map").cloned() {
        state.set_value(&["rlv2", "current", "map"], map)?;
    }
    if let Some(module) = current.get("module").cloned() {
        state.set_value(&["rlv2", "current", "module"], module)?;
    }
    Ok(())
}

pub(super) use grid::{is_portal as in_grid_portal, leave_if_exhausted as grid_leave_if_exhausted};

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
    grid::move_and_battle_start(state, pkg, now, route, stage_id, squad, battle_id)
}

pub fn grid_empty_step(state: &mut PlayerState) -> Result<(), RuleError> {
    grid::empty_step(state)
}

pub fn grid_read_step_zero(state: &mut PlayerState) -> Result<(), RuleError> {
    grid::read_step_zero(state)
}

pub(super) fn grid_entry_target(detail: &Record<'_>, choice: &str) -> Option<(String, usize)> {
    grid::resolve_target(detail, choice)
}

pub(super) fn enter_grid(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
    zone: i64,
    now: i64,
) -> Result<(), RuleError> {
    grid::enter(state, detail, current, player, choice, zone, now)
}
