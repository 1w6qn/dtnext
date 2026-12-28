use crate::reset::game_day_start_from_key;
use crate::stage::STAGE_TABLE;
use dtnext_data::{Package, Record};

pub use crate::tables::OPEN_SERVER_TABLE;

pub fn lookup<'a>(data: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    let entries = data.list(field)?;
    entries
        .records()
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
        .keys(STAGE_TABLE, "ForceOpenTable")
        .unwrap_or_default()
        .iter()
        .filter_map(|id| {
            let period = package.record(STAGE_TABLE, "ForceOpenTable", id)?;
            let open_zones = period.list("ForceOpenList")?;
            if !zones.iter().all(|zone| {
                (0..open_zones.len()).any(|index| open_zones.str(index) == Some(zone))
            }) {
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

pub fn remaining_open_days(
    mut remaining: i64,
    from_day: i64,
    today: i64,
    granted_at: Option<i64>,
    paused: impl Fn(i64) -> bool,
) -> i64 {
    // 公共全开可在中午或下午开始。当天才取得个人资格时，只看资格生效后的时段。
    for day in from_day..today {
        if remaining <= 0 {
            break;
        }
        let start = game_day_start_from_key(day);
        if !paused(granted_at.map_or(start, |ts| ts.max(start))) {
            remaining -= 1;
        }
    }
    remaining
}
