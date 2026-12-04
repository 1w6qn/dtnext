//! 活动内容包的只读查询；期次选择和时间判定由调用方负责。

use dtnext_data::{List, Package, Record};

/// 仅用于原本同时核对活动类型名、索引键与行内 Id 的活动。
pub(in crate::activities) fn verified_basic<'a>(package: &'a Package, id: &str, kind: &str) -> Option<Record<'a>> {
    let row = package.record("activity_table", "BasicInfo", id)?;
    let name = package.enum_name("enum__Torappu_ActivityType", row.i64("Type")?)?;
    (name == kind && row.str("Id") == Some(id)).then_some(row)
}

fn detail_list<'a>(package: &'a Package, field: &str) -> Option<List<'a>> {
    package
        .root_record("activity_table", "clz_Torappu_ActivityTable")?
        .table("Activity")?
        .list(field)
}

fn rows(list: Option<List<'_>>) -> impl Iterator<Item = Record<'_>> {
    list.into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
}

fn key_values(list: Option<List<'_>>) -> impl Iterator<Item = (&str, Record<'_>)> {
    rows(list).filter_map(|row| Some((row.str("Key")?, row.table("Value")?)))
}

/// 在第一个匹配的键停止；即使缺少 Value，也不改用后面同名的行。
pub(in crate::activities) fn first_detail<'a>(package: &'a Package, field: &str, id: &str) -> Option<Record<'a>> {
    rows(detail_list(package, field))
        .find(|row| row.str("Key") == Some(id))?
        .table("Value")
}

/// 跳过缺少键或值的行，保留内容包的顺序与重复键。
pub(in crate::activities) fn detail_entries<'a>(
    package: &'a Package,
    field: &str,
) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    key_values(detail_list(package, field))
}

pub(crate) fn dictionary<'a>(
    record: Record<'a>,
    field: &str,
) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    key_values(record.list(field))
}
