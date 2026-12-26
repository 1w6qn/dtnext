pub use dtnext_data::tables::CAMPAIGN_TABLE;
use crate::prelude::*;

pub fn campaign_root(package: &Package) -> Option<Record<'_>> {
    package.root(CAMPAIGN_TABLE)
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
