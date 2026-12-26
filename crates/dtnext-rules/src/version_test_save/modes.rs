use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::RETRO_TABLE;
use crate::mainss;

fn seed_owned_base_operators(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};

    let Some(roster) = state.object_snapshot(&["troop", "chars"]) else { return Ok(()) };
    let existing = state.object_row(&["building", "chars"]);
    let missing: Vec<_> = roster.entries().filter_map(|(key, operator)| {
        let instance = key.parse::<i64>().ok().filter(|id| *id > 0)?;
        if existing.and_then(|rows| rows.member(key)).is_some() {
            return None;
        }
        let char_id = operator.get_str("charId")?;
        package.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id)?;
        Some((key, instance, char_id))
    }).collect();
    if missing.is_empty() {
        return Ok(());
    }

    // 房间槽位是派驻的主记录；只给缺失记录恢复反向索引，不调整任何席位。
    let slots = state.object_snapshot(&["building", "roomSlots"]).unwrap_or_default();
    let mut assignments = BTreeMap::new();
    for (slot_id, slot) in slots.entries() {
        for (index, instance) in crate::room::occupied_seats(slot) {
            assignments.entry(instance)
                .and_modify(|seat| *seat = None)
                .or_insert(Some((slot_id, index as i64)));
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

pub(super) fn seed_standard_access(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    open_retro_blocks(state, package, now)?;
    seed_owned_base_operators(state, package, now)
}

fn open_retro_blocks(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let mut ids = package
        .keys(RETRO_TABLE, "RetroActList")
        .unwrap_or_default();
    ids.sort_unstable();
    for id in ids {
        let row = some_or!(package.record(RETRO_TABLE, "RetroActList", &id), continue);
        let kind = package.enum_name("enum__Torappu_RetroType", row.i64_or_zero("Type"));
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
