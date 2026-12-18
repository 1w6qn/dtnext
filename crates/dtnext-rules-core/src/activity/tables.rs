//! 活动内容包的只读查询；期次选择和时间判定由调用方负责。

use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_CLASS, ACTIVITY_TABLE};
use dtnext_data::record::key_values;
use dtnext_data::{List, Package, Record};

/// 仅用于原本同时核对活动类型名、索引键与行内 Id 的活动。
pub fn verified_basic<'a>(package: &'a Package, id: &str, kind: &str) -> Option<Record<'a>> {
    let row = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)?;
    let name = package.enum_name("enum__Torappu_ActivityType", row.i64("Type")?)?;
    (name == kind && row.str("Id") == Some(id)).then_some(row)
}

pub fn detail_list<'a>(package: &'a Package, field: &str) -> Option<List<'a>> {
    package
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?
        .table("Activity")?
        .list(field)
}

/// 在第一个匹配的键停止；即使缺少 Value，也不改用后面同名的行。
pub fn first_detail<'a>(package: &'a Package, field: &str, id: &str) -> Option<Record<'a>> {
    detail_list(package, field)?
        .find_by_str("Key", id)?
        .table("Value")
}

/// 跳过缺少键或值的行，保留内容包的顺序与重复键。
pub fn detail_entries<'a>(
    package: &'a Package,
    field: &str,
) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    key_values(detail_list(package, field))
}

pub fn dictionary<'a>(
    record: Record<'a>,
    field: &str,
) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    key_values(record.list(field))
}
