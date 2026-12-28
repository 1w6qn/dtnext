//! 制造站和加工站的配方共用字段。材料类型分别按枚举名和序号保存。

use std::collections::HashMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::BUILDING_TABLE;
use self::formula_unlock::{RoomRequirement, StageRequirement};

/// 同一余额的成本须先合并，制造和加工均按能付清的整批数结算。
pub(super) fn affordable_batches<'a>(
    state: &mut PlayerState,
    requested: i64,
    costs: impl IntoIterator<Item = (crate::item::Resource<'a>, i64)>,
) -> i64 {
    costs.into_iter().fold(requested, |batches, (resource, cost)| {
        batches.min(resource.balance(state).max(0) / cost)
    })
}

pub struct Fields<C> {
    pub formula_id: String,
    pub item_id: String,
    pub count: i64,
    pub costs: Vec<C>,
    pub require_rooms: Vec<RoomRequirement>,
    pub require_stages: Vec<StageRequirement>,
}

pub(super) fn entries<T>(
    row: Record<'_>,
    field: &str,
    decode: impl Fn(Record<'_>) -> Option<T>,
) -> Option<Vec<T>> {
    let list = row.list(field)?;
    (0..list.len()).map(|i| decode(list.table(i)?)).collect()
}

pub(super) fn load<C, T>(
    package: &Package,
    field: &str,
    malformed: &str,
    cost: impl Fn(String, i64, i64) -> Option<C>,
    build: impl Fn(Fields<C>, Record<'_>) -> Option<T>,
) -> HashMap<String, T> {
    let decode = |id: &str, row: Record<'_>| {
        if row.str("FormulaId") != Some(id) {
            return None;
        }
        let fields = Fields {
            formula_id: id.to_owned(),
            item_id: row.nonempty_str("ItemId")?.to_owned(),
            count: row.i64("Count").filter(|&n| n > 0)?,
            costs: entries(row, "Costs", |bundle| {
                cost(
                    bundle.nonempty_str("Id")?.to_owned(),
                    bundle.enum_value("Type")?,
                    bundle.i64("Count").filter(|&n| n > 0)?,
                )
            })?,
            require_rooms: entries(row, "RequireRooms", |room| Some(RoomRequirement {
                room_flag: room.enum_value("RoomId")?,
                room_level: room.i64("RoomLevel")?,
                room_count: room.i64("RoomCount")?,
            }))?,
            require_stages: entries(row, "RequireStages", |stage| Some(StageRequirement {
                stage_id: stage.nonempty_str("StageId")?.to_owned(),
                rank: stage.i64("Rank")?,
            }))?,
        };
        build(fields, row)
    };
    let mut out = HashMap::new();
    for (id, row) in package.records(BUILDING_TABLE, field) {
        let Some(formula) = decode(id, row) else {
            tracing::warn!(formula_id = id, "{malformed}");
            continue;
        };
        out.insert(id.to_owned(), formula);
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
        if let Some(slots) = state.object_rows(&["building", "roomSlots"]) {
            for (_, slot) in slots {
                let room_id = some_or!(slot.get_str("roomId"), continue);
                let flag = some_or!(room_type_flag(&room_id), continue);
                let level = crate::construction::completed_level(slot).unwrap_or_default();
                if level == 0 {
                    continue;
                }
                *snapshot.counts.entry(flag).or_insert(0) += 1;
                let best = snapshot.max_levels.entry(flag).or_insert(0);
                *best = (*best).max(level);
            }
        }
        for room_id in ext_object_keys(state, &["building", "maxLevelReached"]) {
            let flag = some_or!(room_type_flag(&room_id), continue);
            let reached = ext_get_i64(state, &["building", "maxLevelReached", &room_id]).unwrap_or(0);
            let best = snapshot.max_levels.entry(flag).or_insert(0);
            *best = (*best).max(reached);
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
