//! Same-package room configuration, completion, dorm policy and historical state.

pub mod construction {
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
}

pub mod diy {
    use std::collections::BTreeMap;

    use dtnext_state::PlayerState;
    use dtnext_rules_core::{RuleOptionExt, RuleResult};

    pub fn completed_dorm_level(state: &mut PlayerState, slot: &str) -> Option<i64> {
        crate::construction::completed_room_level(state, slot, crate::room::DORMITORY_ROOM)
    }

    pub fn clamp_room_comfort(
        package: Option<&dtnext_data::Package>,
        room: &str,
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
        let field = match room {
            "DORMITORY" => "DormData",
            "PRIVATE" => "PrivateRoomData",
            _ => return Ok(raw),
        };
        let limit = crate::construction::facility_phase(package, field, level)
            .and_then(|phase| phase.i64("DecorationLimit"))
            .filter(|limit| *limit > 0)
            .or_internal("缺少当前房间等级的氛围上限")?;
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
        clamp_room_comfort(package, "DORMITORY", completed_dorm_level(state, slot), stored)
    }

    pub(crate) fn dorm_comforts(
        state: &mut PlayerState,
        package: &dtnext_data::Package,
    ) -> RuleResult<BTreeMap<String, i64>> {
        crate::room::slot_ids(state, crate::room::DORMITORY_ROOM).into_iter()
            .map(|slot| {
                let comfort = effective_dorm_comfort(state, Some(package), &slot)?;
                Ok((slot, comfort))
            })
            .collect()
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
