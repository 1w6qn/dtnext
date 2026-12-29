//! 制造站和加工站的配方共用字段。材料类型分别按枚举名和序号保存。

pub mod unlock;

use std::collections::HashMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::BUILDING_TABLE;
use unlock::{RoomRequirement, StageRequirement};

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
