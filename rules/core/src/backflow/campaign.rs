pub use dtnext_data::tables::CAMPAIGN_TABLE;
use crate::prelude::*;

pub fn campaign_root(package: &Package) -> Option<Record<'_>> {
    package.root(CAMPAIGN_TABLE)
}

pub fn in_period(entry: Record<'_>, now: i64) -> bool {
    let Some((start, end)) = entry.i64("StartTs").zip(entry.i64("EndTs")) else { return false };
    start <= now && (end <= 0 || now <= end)
}

pub fn active_period<'a>(root: Record<'a>, field: &str, now: i64) -> Option<Record<'a>> {
    let list = root.list(field)?;
    list.records()
        .filter_map(|entry| match field {
            "CampaignGroups" => entry.table("Value"),
            _ => Some(entry),
        })
        .filter(|entry| in_period(*entry, now))
        .max_by_key(|entry| entry.i64("StartTs"))
}

pub(super) fn training_publicly_open(package: &Package, now: i64) -> bool {
    campaign_root(package)
        .and_then(|data| active_period(data, "CampaignTrainingAllOpenTimes", now))
        .is_some()
}
