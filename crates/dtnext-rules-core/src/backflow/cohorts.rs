pub mod campaign {
    use crate::prelude::*;

    pub const CAMPAIGN_TABLE: &str = "campaign_table";

    pub fn campaign_root(package: &Package) -> Option<Record<'_>> {
        package.root_record(CAMPAIGN_TABLE, "clz_Torappu_CampaignTable")
    }

    pub fn in_period(entry: Record<'_>, now: i64) -> bool {
        let start = entry.i64_or_zero("StartTs");
        let end = entry.i64_or_zero("EndTs");
        start <= now && (end <= 0 || now <= end)
    }

    pub fn active_period<'a>(root: Record<'a>, field: &str, now: i64) -> Option<Record<'a>> {
        let list = root.list(field)?;
        list.records()
            .map(|entry| entry.table("Value").unwrap_or(entry))
            .filter(|entry| in_period(*entry, now))
            .max_by_key(|entry| entry.i64_or_zero("StartTs"))
    }

    pub(super) fn training_publicly_open(package: &Package, now: i64) -> bool {
        campaign_root(package)
            .and_then(|data| active_period(data, "CampaignTrainingAllOpenTimes", now))
            .is_some()
    }
}

pub mod open_server {
    use crate::stage::STAGE_TABLE;
    use dtnext_data::{Package, Record};

    pub use crate::tables::{OPEN_SERVER_ROOT_CLASS, OPEN_SERVER_TABLE};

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
}
