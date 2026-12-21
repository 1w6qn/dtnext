pub use dtnext_rules_core::tables::BUILDING_TABLE;
pub const ROOMS_CONTAINER: &str = "Rooms";
pub const ROOM_UNLOCK_CONDS_CONTAINER: &str = "RoomUnlockConds";
pub const ITEM_TYPE_GOLD: i64 = 4;

pub use dtnext_data::enums::{room_type_flag, ROOM_TYPE_FUNCTIONAL};
pub const ELEVATOR_ROOM: &str = "ELEVATOR";
pub const CORRIDOR_ROOM: &str = "CORRIDOR";

pub fn completed_slot_level(slot_state: i64, level: i64) -> i64 {
    match slot_state {
        2 => level,
        1 => level.saturating_sub(1),
        _ => 0,
    }
    .max(0)
}
