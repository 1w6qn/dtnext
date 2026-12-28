use dtnext_data::record::key_values;
use dtnext_data::{List, Package, Record};

pub fn verified_basic<'a>(package: &'a Package, id: &str, kind: &str) -> Option<Record<'a>> {
    let row = package.activity_info(id)?;
    let name = row.enum_name("Type", dtnext_data::enums::ACTIVITY_TYPE)?;
    (name == kind && row.str("Id") == Some(id)).then_some(row)
}

pub fn activity_ids(package: &Package, kind: &str) -> Vec<String> {
    use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
    let mut ids = package.keys(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO).unwrap_or_default();
    ids.retain(|id| verified_basic(package, id, kind).is_some());
    ids.sort();
    ids
}

// 同区域的突袭和不同难度关卡并不共享限时掉落。活动期与解锁条件由各活动判断。
pub fn timely_token(package: &Package, group: &str, stage: &str, token: &str) -> bool {
    package.record(crate::stage::STAGE_TABLE, "TimelyTable", group)
        .and_then(|group| group.dict_record("DropInfo", stage))
        .is_some_and(|info| info.records("DisplayDetailRewards").any(|entry| {
            entry.str("Id") == Some(token) && entry.enum_value("DropType") == Some(3)
        }))
}

pub fn detail_list<'a>(package: &'a Package, field: &str) -> Option<List<'a>> {
    package.activity_data()?.list(field)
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
