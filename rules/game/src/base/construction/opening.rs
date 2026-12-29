use std::collections::BTreeMap;

use super::clearing::write_cleared_slot;
use super::layout::{layout_id, touch_max_level};
use super::*;

// PC 2.8.01 的首页入口按该关卡的 PASS 评级开放，建筑表只提供布局和中枢位置。
pub(crate) const UNLOCK_STAGE: &str = "main_00-11";

pub fn sync_base(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let slots = room_slots(state);
    if slots.is_empty() {
        if !dtnext_rules_core::activity::stage_cleared(state, UNLOCK_STAGE) {
            return Ok(());
        }
        open_control(state, package, now)?;
    } else {
        blueprint::repair_maxed_capacity(state, package, &slots)?;
    }
    sync_operators(state, package, now)
}

fn open_control(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let root = package.root(BUILDING_TABLE).or_internal("基建首次解锁缺少基建表")?;
    let control = root.require_str("ControlSlotId")?;
    let layout = layout_id(state, package).or_internal("基建首次解锁缺少初始布局")?;
    let slot = package.building_layout(&layout).and_then(|row| row.dict_record("Slots", control))
        .or_internal("初始布局缺少控制中枢")?;
    let capacity = root.require_i64("InitMaxLabor")? + slot.require_i64("ProvideLabor")?;
    let now = now.max(crate::accrue::building_clock(state).unwrap_or(now));
    state.set_value(&["building", "layout"], json!(layout))?;
    seed_control(state, package, control, 1)?;
    // 未取得首解锁余额抓包，按清理地块时同时获得其无人机的规则初始化。
    let labor = ["building", "status", "labor"];
    if state.object_len(&labor).unwrap_or(0) == 0 {
        state.set_value(&labor, initial_labor(capacity, now))?;
    }
    ext_set_i64(state, crate::accrue::CLOCK, now)?;
    state.set_i64(&["event", "building"], crate::reset::next_daily_boundary(now))?;
    crate::settings::initialize_building_assist_slots(state)?;
    Ok(())
}

pub(super) fn seed_control(state: &mut PlayerState, package: &Package, slot: &str, level: i64) -> RuleResult {
    write_cleared_slot(state, slot, Some("CONTROL"), level)?;
    write_room_capacity(state, package, "CONTROL", slot, level)?;
    touch_max_level(state, "CONTROL", level)
}

pub(super) fn initial_labor(capacity: i64, now: i64) -> Value {
    json!({
        "value": capacity, "maxValue": capacity, "lastUpdateTime": now,
        "buffSpeed": 0, "processPoint": 0.0,
    })
}

fn operator_record(char_id: &str, now: i64, seat: Option<(&str, i64)>, private: &[&str]) -> Value {
    let (room, index) = seat.unwrap_or(("", -1));
    let empty = json!({"add": -1, "ts": 0});
    json!({
        "charId": char_id, "lastApAddTime": now, "ap": crate::MAX_AP,
        "roomSlotId": room, "index": index, "changeScale": 0, "workTime": 0,
        "privateRooms": private,
        "bubble": {"normal": empty, "assist": empty, "private": empty},
    })
}

pub(crate) fn add_operator(
    state: &mut PlayerState, key: &str, char_id: &str, now: i64,
) -> RuleResult {
    state.set_if_missing_or_null(&["building", "chars", key], || operator_record(char_id, now, None, &[]))?;
    Ok(())
}

pub(crate) fn sync_operators(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let Some(roster) = state.object_snapshot(&["troop", "chars"]) else { return Ok(()) };
    let existing = state.object_row(&["building", "chars"]);
    let mut missing: Vec<_> = roster.entries().filter_map(|(key, operator)| {
        if existing.and_then(|rows| rows.member(key)).is_some_and(|row| !row.is_null()) {
            return None;
        }
        let instance = key.parse::<i64>().ok().filter(|id| *id > 0)?;
        let char_id = operator.get_str("charId")?;
        package.character(&char_id)?;
        Some((instance, key, char_id))
    }).collect();
    if missing.is_empty() {
        return Ok(());
    }
    missing.sort_unstable_by_key(|&(instance, ..)| instance);

    // 房间槽位是派驻的主记录。只给缺失的干员补反向索引，不改已有心情和席位。
    let slots = room_slots(state);
    let mut seats = BTreeMap::new();
    for (slot_id, slot) in slots.entries() {
        for (index, instance) in crate::room::occupied_seats(slot) {
            seats.entry(instance)
                .and_modify(|seat| *seat = None)
                .or_insert(Some((slot_id, index as i64)));
        }
    }
    let rooms = state.object_snapshot(&["building", "rooms", "PRIVATE"]).unwrap_or_default();
    let mut private = BTreeMap::<i64, Vec<&str>>::new();
    for (slot_id, room) in rooms.entries() {
        if let Some(Value::Array(owners)) = room.get_value("owners") {
            for id in owners.iter().filter_map(Value::as_i64) {
                private.entry(id).or_default().push(slot_id);
            }
        }
    }
    for (instance, key, char_id) in missing {
        let seat = seats.get(&instance).copied().flatten();
        let mut owned = private.remove(&instance).unwrap_or_default();
        owned.sort_unstable();
        state.set_value(&["building", "chars", key], operator_record(&char_id, now, seat, &owned))?;
    }
    Ok(())
}
