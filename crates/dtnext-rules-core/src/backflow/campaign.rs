//! 剿灭作战开放时段与训练场景全开查询。

use dtnext_data::{Package, Record};

pub const CAMPAIGN_TABLE: &str = "campaign_table";

pub fn campaign_root(package: &Package) -> Option<Record<'_>> {
    package.root_record(CAMPAIGN_TABLE, "clz_Torappu_CampaignTable")
}

pub fn in_period(entry: Record<'_>, now: i64) -> bool {
    let start = entry.i64("StartTs").unwrap_or(0);
    let end = entry.i64("EndTs").unwrap_or(0);
    start <= now && (end <= 0 || now <= end)
}

pub fn active_period<'a>(root: Record<'a>, field: &str, now: i64) -> Option<Record<'a>> {
    let list = root.list(field)?;
    (0..list.len())
        .filter_map(|index| list.table(index))
        .map(|entry| entry.table("Value").unwrap_or(entry))
        .filter(|entry| in_period(*entry, now))
        .max_by_key(|entry| entry.i64("StartTs").unwrap_or(0))
}

pub(super) fn training_publicly_open(package: &Package, now: i64) -> bool {
    campaign_root(package).and_then(|data| active_period(data, "CampaignTrainingAllOpenTimes", now)).is_some()
}
