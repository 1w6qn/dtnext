/// 房间与解锁条件的所在表（内容包 manifest 的字段名）。
pub use dtnext_rules_core::tables::BUILDING_TABLE;
/// Rooms 容器（按 roomId 取记录）。
pub const ROOMS_CONTAINER: &str = "Rooms";
/// RoomUnlockConds 容器（按 condId 取记录）。
pub const ROOM_UNLOCK_CONDS_CONTAINER: &str = "RoomUnlockConds";
/// ItemType 枚举里 GOLD 的序号（Torappu.ItemType）。
pub const ITEM_TYPE_GOLD: i64 = 4;

/// RoomType 位标志：FUNCTIONAL（「功能房间数」条件，不含电梯/走廊）。
pub const ROOM_TYPE_FUNCTIONAL: i64 = 3710;
/// 电梯的房间类型名（FUNCTIONAL 条件里排除）。
pub const ELEVATOR_ROOM: &str = "ELEVATOR";
/// 走廊的房间类型名。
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

/// 达到某等级的指定类型房间数（ty 是 RoomType 位标志，可与 room_type_flag 相与）。
/// 升级中的线值是目标而不是已达等级；一级施工还没有可用设施。
pub fn completed_slot_level(slot_state: i64, level: i64) -> i64 {
    match slot_state {
        2 => level,
        1 => level.saturating_sub(1),
        _ => 0,
    }
    .max(0)
}
