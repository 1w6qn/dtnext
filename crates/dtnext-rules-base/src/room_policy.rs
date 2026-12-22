//! Same-package room configuration, completion, dorm policy and historical state.

pub mod construction {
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
}

pub mod diy {
    use dtnext_state::PlayerState;

    pub fn completed_dorm_level(state: &mut PlayerState, slot: &str) -> Option<i64> {
        let path = ["building", "roomSlots", slot];
        let room = state.get(&path)?;
        if room["roomId"].as_str() != Some("DORMITORY") {
            return None;
        }
        Some(crate::construction::completed_slot_level(
            room["state"].as_i64()?,
            room["level"].as_i64()?,
        ))
    }

    pub fn clamp_dorm_comfort(
        package: Option<&dtnext_data::Package>,
        level: Option<i64>,
        raw: i64,
    ) -> i64 {
        let raw = raw.max(0);
        let (Some(package), Some(level)) = (package, level) else {
            return raw;
        };
        if level == 0 {
            return 0;
        }
        let limit = usize::try_from(level - 1).ok().and_then(|index| {
            package
                .root_record(crate::room::BUILDING_TABLE, "clz_Torappu_BuildingData")?
                .table("DormData")?
                .list("Phases")?
                .table(index)?
                .i64("DecorationLimit")
                .filter(|limit| *limit > 0)
        });
        limit.map_or(raw, |limit| raw.min(limit))
    }

    /// 客户端的 comfort 已是有效值。读时也为仍含旧超限值的活档封顶，
    /// 不写入存档，也不改已发放的奖励。
    pub fn effective_dorm_comfort(
        state: &mut PlayerState,
        package: Option<&dtnext_data::Package>,
        slot: &str,
    ) -> i64 {
        let stored = state.get_i64_or_zero(&["building", "rooms", "DORMITORY", slot, "comfort"]);
        clamp_dorm_comfort(package, completed_dorm_level(state, slot), stored)
    }
}

pub mod historical {
    use dtnext_data::Package;
    use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};

    pub fn dorm_lock_active(package: &Package, now: i64) -> Option<bool> {
        let time = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)?
            .table("StationManageConstData")?
            .i64("DormLockUpdateTime")
            .filter(|time| *time > 0)?;
        Some(now >= time)
    }
}
