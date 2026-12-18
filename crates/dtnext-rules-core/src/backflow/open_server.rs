//! 开服活动配置和资源关全服开放时段。

use dtnext_data::{Package, Record};

/// open_server_table 根类（FlatBuffers 根记录）。
pub const OPEN_SERVER_TABLE: &str = "open_server_table";
pub const OPEN_SERVER_ROOT_CLASS: &str = "clz_Torappu_OpenServerSchedule";

pub fn lookup<'a>(data: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    let entries = data.list(field)?;
    (0..entries.len())
        .filter_map(|index| entries.table(index))
        .find(|entry| entry.str("Key") == Some(key))?
        .table("Value")
}

pub fn force_open_periods(package: &Package, zone: Option<&str>) -> Vec<(i64, i64)> {
    let zones = zone.map(|zone| vec![zone.to_string()]).unwrap_or_else(|| {
        package
            .keys("zone_table", "WeeklyAdditionInfo")
            .unwrap_or_default()
    });
    if zones.is_empty() {
        return Vec::new();
    }
    package
        .keys("stage_table", "ForceOpenTable")
        .unwrap_or_default()
        .iter()
        .filter_map(|id| {
            let period = package.record("stage_table", "ForceOpenTable", id)?;
            let open_zones = period.list("ForceOpenList")?;
            if !zones
                .iter()
                .all(|zone| (0..open_zones.len()).any(|index| open_zones.str(index) == Some(zone)))
            {
                return None;
            }
            Some((period.i64("StartTime")?, period.i64("EndTime")?))
        })
        .collect()
}

pub fn force_open_at(periods: &[(i64, i64)], now: i64) -> bool {
    periods
        .iter()
        .any(|&(start, end)| start <= now && now <= end)
}
