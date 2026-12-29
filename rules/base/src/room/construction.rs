use dtnext_data::{Package, Record};
use dtnext_state::{ObjectRow, PlayerState};
pub use dtnext_rules_core::tables::BUILDING_TABLE;
pub use dtnext_data::tables::ROOMS_CONTAINER;
pub const ROOM_UNLOCK_CONDS_CONTAINER: &str = "RoomUnlockConds";
pub const ITEM_TYPE_GOLD: i64 = 4;

pub use dtnext_data::enums::{room_type_flag, ROOM_TYPE_FUNCTIONAL};
pub const ELEVATOR_ROOM: &str = "ELEVATOR";
pub const CORRIDOR_ROOM: &str = "CORRIDOR";

pub(crate) fn phase_at(data: Record<'_>, level: i64) -> Option<Record<'_>> {
    data.list("Phases")?.table(usize::try_from(level.checked_sub(1)?).ok()?)
}

pub fn phase_record<'a>(package: &'a Package, room_id: &str, level: i64) -> Option<Record<'a>> {
    phase_at(package.building_room(room_id)?, level)
}

pub(crate) fn facility_phase<'a>(package: &'a Package, field: &str, level: i64) -> Option<Record<'a>> {
    phase_at(package.root(BUILDING_TABLE)?.table(field)?, level)
}

pub fn completed_level(slot: ObjectRow<'_>) -> Option<i64> {
    Some(completed_slot_level(slot.get_i64("state")?, slot.get_i64("level")?))
}

pub fn completed_room_level(state: &mut PlayerState, slot: &str, room_id: &str) -> Option<i64> {
    state.object_row(&["building", "roomSlots", slot])
        .filter(|row| row.get_str("roomId").as_deref() == Some(room_id))
        .and_then(completed_level)
}

fn levels<'a>(state: &'a mut PlayerState, kind: &'a str) -> impl Iterator<Item = i64> + 'a {
    state.object_rows(&["building", "roomSlots"]).into_iter().flatten()
        .filter(move |(_, slot)| slot.get_str("roomId").as_deref() == Some(kind))
        .map(|(_, slot)| completed_level(slot).unwrap_or_default())
}

pub fn highest_level(state: &mut PlayerState, kind: &str) -> i64 {
    levels(state, kind).max().unwrap_or_default()
}

pub fn unique_level(state: &mut PlayerState, kind: &str) -> i64 {
    let mut matches = levels(state, kind);
    let level = matches.next().unwrap_or_default();
    if matches.next().is_some() { 0 } else { level }
}

pub fn completed_slot_level(slot_state: i64, level: i64) -> i64 {
    match slot_state {
        2 => level,
        1 => level.saturating_sub(1),
        _ => 0,
    }
    .max(0)
}
