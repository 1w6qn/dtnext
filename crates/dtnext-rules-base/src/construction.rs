pub use dtnext_rules_core::tables::BUILDING_TABLE;
pub const ROOMS_CONTAINER: &str = "Rooms";
pub const ROOM_UNLOCK_CONDS_CONTAINER: &str = "RoomUnlockConds";
pub const ITEM_TYPE_GOLD: i64 = 4;

/// RoomType 位标志：FUNCTIONAL（「功能房间数」条件，不含电梯/走廊）。
pub const ROOM_TYPE_FUNCTIONAL: i64 = 3710;
pub const ELEVATOR_ROOM: &str = "ELEVATOR";
pub const CORRIDOR_ROOM: &str = "CORRIDOR";

/// Torappu.BuildingData.RoomType 是位标志而非枚举序号
/// （CONTROL=1 / POWER=2 / MANUFACTURE=4 / SHOP=8 / DORMITORY=16 / MEETING=32 /
/// HIRE=64 / ELEVATOR=128 / CORRIDOR=256 / TRADING=512 / WORKSHOP=1024 /
/// TRAINING=2048 / PRIVATE=4096 / RECYCLE=8192 / FUNCTIONAL=3710 / ALL=8191）。
pub fn room_type_flag(room_id: &str) -> Option<i64> {
    Some(match room_id {
        "NONE" => 0,
        "CONTROL" => 1,
        "POWER" => 2,
        "MANUFACTURE" => 4,
        "SHOP" => 8,
        "DORMITORY" => 16,
        "MEETING" => 32,
        "HIRE" => 64,
        "ELEVATOR" => 128,
        "CORRIDOR" => 256,
        "TRADING" => 512,
        "WORKSHOP" => 1024,
        "TRAINING" => 2048,
        "PRIVATE" => 4096,
        "RECYCLE" => 8192,
        "FUNCTIONAL" => ROOM_TYPE_FUNCTIONAL,
        "ALL" => 8191,
        _ => return None,
    })
}

pub fn completed_slot_level(slot_state: i64, level: i64) -> i64 {
    match slot_state {
        2 => level,
        1 => level.saturating_sub(1),
        _ => 0,
    }
    .max(0)
}
