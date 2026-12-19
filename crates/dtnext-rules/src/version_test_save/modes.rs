use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_rules_core::tables::RETRO_TABLE;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::{mainss, RuleError};

fn seed_owned_base_operators(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};

    let Some(roster) = state.get(&["troop", "chars"]) else {
        return Ok(());
    };
    let existing = state.get(&["building", "chars"]);
    let missing: Vec<_> = roster.as_object().into_iter().flatten().filter_map(|(key, operator)| {
        let instance = key.parse::<i64>().ok().filter(|id| *id > 0)?;
        let char_id = operator["charId"].as_str()?;
        if existing.as_ref().is_some_and(|rows| rows.get(key).is_some())
            || package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id).is_none()
        {
            return None;
        }
        Some((key.as_str(), instance, char_id))
    }).collect();
    if missing.is_empty() {
        return Ok(());
    }

    // 房间槽位是派驻的主记录；只给缺失记录恢复反向索引，不调整任何席位。
    let slots = state.get(&["building", "roomSlots"]);
    let mut assignments = BTreeMap::new();
    for (slot_id, slot) in slots.as_ref().and_then(Value::as_object).into_iter().flatten() {
        for (index, value) in slot["charInstIds"].as_array().into_iter().flatten().enumerate() {
            if let Some(instance) = value.as_i64().filter(|id| *id > 0) {
                assignments.entry(instance)
                    .and_modify(|seat| *seat = None)
                    .or_insert(Some((slot_id.as_str(), index as i64)));
            }
        }
    }
    for (key, instance, char_id) in missing {
        let (room, index) = assignments.get(&instance).copied().flatten().unwrap_or(("", -1));
        state.set_value(&["building", "chars", key, "charId"], json!(char_id))?;
        state.set_i64(&["building", "chars", key, "lastApAddTime"], now)?;
        state.set_i64(&["building", "chars", key, "ap"], crate::MAX_AP)?;
        state.set_value(&["building", "chars", key, "roomSlotId"], json!(room))?;
        state.set_i64(&["building", "chars", key, "index"], index)?;
        state.set_i64(&["building", "chars", key, "changeScale"], 0)?;
        state.set_i64(&["building", "chars", key, "workTime"], 0)?;
        state.set_value(&["building", "chars", key, "privateRooms"], json!([]))?;
        for kind in ["normal", "assist", "private"] {
            state.set_i64(&["building", "chars", key, "bubble", kind, "add"], -1)?;
            state.set_i64(&["building", "chars", key, "bubble", kind, "ts"], 0)?;
        }
    }
    Ok(())
}

/// Seed ordinary access, settle earned restoration grants, and initialize
/// personnel without generating mode runs, season counters or battle reports.
pub(super) fn seed_standard_access(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Result<(), RuleError> {
    open_retro_blocks(state, package, now)?;
    crate::retro::settle_template_retro_trails(state, package, now)?;
    seed_owned_base_operators(state, package, now)
}

fn open_retro_blocks(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let mut ids = package
        .keys(RETRO_TABLE, "RetroActList")
        .unwrap_or_default();
    ids.sort_unstable();
    for id in ids {
        let Some(row) = package.record(RETRO_TABLE, "RetroActList", &id) else {
            continue;
        };
        let kind = package.enum_name("enum__Torappu_RetroType", row.i64("Type").unwrap_or(0));
        if !matches!(kind, Some("SIDESTORY" | "BRANCHLINE"))
            || !row
                .i64("StartTime")
                .is_some_and(|start| start > 0 && start <= now)
            || mainss::is_permanent_block(package, &id)
        {
            continue;
        }
        state.set_value(&["retro", "block", &id, "locked"], Value::Bool(false))?;
        state.set_value(&["retro", "block", &id, "open"], Value::Bool(true))?;
    }
    Ok(())
}
