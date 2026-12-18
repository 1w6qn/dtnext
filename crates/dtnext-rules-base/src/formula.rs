//! 制造站和加工站的配方共用字段。材料类型分别按枚举名和序号保存。

use std::collections::HashMap;

use dtnext_data::{Package, Record};

use dtnext_rules_core::tables::BUILDING_TABLE;
use super::formula_unlock::{RoomRequirement, StageRequirement};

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
                    bundle.i64("Type").unwrap_or(0),
                    bundle.i64("Count").unwrap_or(0),
                ))
            }).collect(),
            require_rooms: row.records("RequireRooms").map(|room| RoomRequirement {
                room_flag: room.i64("RoomId").unwrap_or(0),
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
