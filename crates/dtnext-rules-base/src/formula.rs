//! 制造站和加工站的配方共用字段。材料类型分别按枚举名和序号保存。

use std::collections::HashMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::BUILDING_TABLE;
use self::formula_unlock::{RoomRequirement, StageRequirement};

pub struct Fields<C> {
    pub formula_id: String,
    pub item_id: String,
    pub count: i64,
    pub costs: Vec<C>,
    pub require_rooms: Vec<RoomRequirement>,
    pub require_stages: Vec<StageRequirement>,
}

pub fn load<C, T>(
    package: &Package,
    field: &str,
    malformed: &str,
    cost: impl Fn(String, i64, i64) -> C,
    build: impl Fn(Fields<C>, Record<'_>) -> T,
) -> HashMap<String, T> {
    let mut out = HashMap::new();
    for (key, row) in package.indexed_records(BUILDING_TABLE, field) {
        let (Some(id), Some(item)) = (row.str("FormulaId"), row.str("ItemId")) else {
            if let Ok(key) = std::str::from_utf8(key) {
                tracing::warn!(formula_id = key, "{malformed}");
            }
            continue;
        };
        let fields = Fields {
            formula_id: id.to_owned(),
            item_id: item.to_owned(),
            count: row.i64("Count").unwrap_or(1),
            costs: row.records("Costs").filter_map(|bundle| {
                Some(cost(
                    bundle.str("Id")?.to_owned(),
                    bundle.i64_or_zero("Type"),
                    bundle.i64_or_zero("Count"),
                ))
            }).collect(),
            require_rooms: row.records("RequireRooms").map(|room| RoomRequirement {
                room_flag: room.i64_or_zero("RoomId"),
                room_level: room.i64("RoomLevel").unwrap_or(1),
                room_count: room.i64("RoomCount").unwrap_or(1),
            }).collect(),
            require_stages: row.records("RequireStages").filter_map(|stage| {
                Some(StageRequirement {
                    stage_id: stage.str("StageId")?.to_owned(),
                    rank: stage.i64("Rank").unwrap_or(2),
                })
            }).collect(),
        };
        out.insert(id.to_owned(), build(fields, row));
    }
    out
}

pub mod formula_unlock {
    //! 配方按历史最高等级和当前房间数解锁，降级不会撤销已达到的等级。

    use dtnext_rules_core::some_or;
    use std::collections::HashMap;

    use dtnext_state::PlayerState;

    use crate::construction::room_type_flag;
    use crate::ext::{ext_get_i64, ext_object_keys};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RoomRequirement {
        pub room_flag: i64,
        pub room_level: i64,
        pub room_count: i64,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct StageRequirement {
        pub stage_id: String,
        pub rank: i64,
    }

    #[derive(Debug, Clone, Default)]
    pub struct RoomUnlockSnapshot {
        pub counts: HashMap<i64, i64>,
        pub max_levels: HashMap<i64, i64>,
    }

    pub fn room_unlock_snapshot(state: &mut PlayerState) -> RoomUnlockSnapshot {
        let mut snapshot = RoomUnlockSnapshot::default();
        if let Some(slot_ids) = state.object_keys(&["building", "roomSlots"]) {
            for slot_id in slot_ids {
                let room_id = some_or!(state.get_str(&["building", "roomSlots", &slot_id, "roomId"]), continue);
                let flag = some_or!(room_type_flag(&room_id), continue);
                let raw_level = state.get_i64_or_zero(&["building", "roomSlots", &slot_id, "level"]);
                let status = state.get_i64_or_zero(&["building", "roomSlots", &slot_id, "state"]);
                let level = crate::construction::completed_slot_level(status, raw_level);
                if level == 0 {
                    continue;
                }
                *snapshot.counts.entry(flag).or_insert(0) += 1;
                let best = snapshot.max_levels.entry(flag).or_insert(0);
                if level > *best {
                    *best = level;
                }
            }
        }
        for room_id in ext_object_keys(state, &["building", "maxLevelReached"]) {
            let flag = some_or!(room_type_flag(&room_id), continue);
            let reached = ext_get_i64(state, &["building", "maxLevelReached", &room_id]).unwrap_or(0);
            let best = snapshot.max_levels.entry(flag).or_insert(0);
            if reached > *best {
                *best = reached;
            }
        }
        snapshot
    }

    pub fn requirements_satisfied(
        state: &mut PlayerState,
        rooms: &[RoomRequirement],
        stages: &[StageRequirement],
    ) -> bool {
        let snapshot = room_unlock_snapshot(state);
        requirements_satisfied_with(state, rooms, stages, &snapshot)
    }

    pub fn requirements_satisfied_with(
        state: &mut PlayerState,
        rooms: &[RoomRequirement],
        stages: &[StageRequirement],
        snapshot: &RoomUnlockSnapshot,
    ) -> bool {
        for req in rooms {
            let reached = snapshot
                .max_levels
                .get(&req.room_flag)
                .copied()
                .unwrap_or(0);
            if reached < req.room_level {
                return false;
            }
            let count = snapshot.counts.get(&req.room_flag).copied().unwrap_or(0);
            if count < req.room_count {
                return false;
            }
        }
        for req in stages {
            let stars = state.get_i64_or_zero(&["dungeon", "stages", &req.stage_id, "state"]);
            if stars < req.rank {
                return false;
            }
        }
        true
    }
}
