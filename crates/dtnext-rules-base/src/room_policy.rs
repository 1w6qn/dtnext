//! Same-package room configuration, completion, dorm policy and historical state.

pub mod construction {
    pub use dtnext_rules_core::tables::BUILDING_TABLE;
    pub use dtnext_data::tables::ROOMS_CONTAINER;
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
    use dtnext_state::{ObjectRow, PlayerState};
    use dtnext_rules_core::{RuleOptionExt, RuleResult};

    pub(crate) fn completed_dorm_level_of(room: ObjectRow<'_>) -> Option<i64> {
        Some(crate::construction::completed_slot_level(room.get_i64("state")?, room.get_i64("level")?))
    }

    pub fn completed_dorm_level(state: &mut PlayerState, slot: &str) -> Option<i64> {
        let room = state.object_row(&["building", "roomSlots", slot])?;
        if room.get_str("roomId").as_deref() != Some(crate::room::DORMITORY_ROOM) {
            return None;
        }
        completed_dorm_level_of(room)
    }

    pub fn clamp_dorm_comfort(
        package: Option<&dtnext_data::Package>,
        level: Option<i64>,
        raw: i64,
    ) -> RuleResult<i64> {
        let raw = raw.max(0);
        let (Some(package), Some(level)) = (package, level) else {
            return Ok(raw);
        };
        if level == 0 {
            return Ok(0);
        }
        let limit = package.root(crate::room::BUILDING_TABLE)
            .and_then(|table| table.table("DormData"))
            .and_then(|dorm| dorm.list("Phases"))
            .and_then(|phases| phases.table((level - 1) as usize))
            .and_then(|phase| phase.i64("DecorationLimit"))
            .filter(|limit| *limit > 0)
            .or_internal("缺少当前等级的宿舍氛围上限")?;
        Ok(raw.min(limit))
    }

    /// 客户端的 comfort 已是有效值。读时也为仍含旧超限值的活档封顶，
    /// 不写入存档，也不改已发放的奖励。
    pub fn effective_dorm_comfort(
        state: &mut PlayerState,
        package: Option<&dtnext_data::Package>,
        slot: &str,
    ) -> RuleResult<i64> {
        let stored = state.get_i64_or_zero(&["building", "rooms", "DORMITORY", slot, "comfort"]);
        clamp_dorm_comfort(package, completed_dorm_level(state, slot), stored)
    }
}

pub mod historical {
    use dtnext_data::Package;
    use dtnext_rules_core::tables::BUILDING_TABLE;

    pub fn dorm_lock_active(package: &Package, now: i64) -> Option<bool> {
        let time = package.root(BUILDING_TABLE)?
            .table("StationManageConstData")?
            .i64("DormLockUpdateTime")
            .filter(|time| *time > 0)?;
        Some(now >= time)
    }
}
