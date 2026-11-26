use dtnext_data::{List, Package, Record};

use crate::grant::RewardBundle;

pub(super) const TABLE: &str = "activity_table";
const ROOT: &str = "clz_Torappu_ActivityTable";

pub(super) struct Season<'a> {
    pub id: &'a str,
    pub detail: Record<'a>,
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}

pub(super) fn rows(list: Option<List<'_>>) -> impl Iterator<Item = Record<'_>> {
    list.into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.table(i)))
}

pub(super) fn strings(list: Option<List<'_>>) -> impl Iterator<Item = &str> {
    list.into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.str(i)))
}

fn details(package: &Package) -> impl Iterator<Item = Record<'_>> {
    rows(
        package
            .root_record(TABLE, ROOT)
            .and_then(|root| root.table("Activity"))
            .and_then(|activity| activity.list("DefaultBossRushData")),
    )
}

pub(super) fn is_activity(package: &Package, id: &str) -> bool {
    package
        .record(TABLE, "BasicInfo", id)
        .and_then(|basic| package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?))
        == Some("BOSS_RUSH")
}

pub(super) fn seasons(package: &Package) -> impl Iterator<Item = Season<'_>> {
    details(package).filter_map(|row| {
        let id = row.str("Key")?;
        if !is_activity(package, id) {
            return None;
        }
        let basic = package.record(TABLE, "BasicInfo", id)?;
        let start = basic.i64("StartTime")?;
        let end = basic.i64("EndTime")?;
        let reward_end = basic.i64("RewardEndTime")?;
        if start <= 0 || start > end || end > reward_end {
            return None;
        }
        Some(Season {
            id,
            detail: row.table("Value")?,
            start,
            end,
            reward_end,
        })
    })
}

pub(super) fn season<'a>(package: &'a Package, id: &str) -> Option<Season<'a>> {
    seasons(package).find(|season| season.id == id)
}

fn by_key<'a>(list: Option<List<'a>>, key: &str) -> Option<Record<'a>> {
    rows(list).find(|row| row.str("Key") == Some(key))
}

impl<'a> Season<'a> {
    pub fn stage_ids(&self) -> impl Iterator<Item = &'a str> {
        rows(self.detail.list("StageAdditionDataMap")).filter_map(|row| row.str("Key"))
    }

    pub fn stage(&self, id: &str) -> Option<Record<'a>> {
        by_key(self.detail.list("StageAdditionDataMap"), id)?.table("Value")
    }

    pub fn team(&self, id: &str) -> Option<Record<'a>> {
        by_key(self.detail.list("TeamDataMap"), id)?.table("Value")
    }

    pub fn constants(&self) -> Option<Record<'a>> {
        self.detail.table("ConstData")
    }

    pub fn drops(&self, stage: &str) -> impl Iterator<Item = (i64, Record<'a>)> {
        rows(by_key(self.detail.list("StageDropDataMap"), stage).and_then(|row| row.list("Value")))
            .filter_map(|row| Some((row.i64("Key").unwrap_or(0), row.table("Value")?)))
    }

    pub fn relics(&self) -> impl Iterator<Item = Record<'a>> {
        rows(self.detail.list("RelicList"))
    }

    fn levels(&self, relic: &str) -> impl Iterator<Item = (i64, i64)> + use<'a> {
        let list = by_key(self.detail.list("RelicLevelInfoDataMap"), relic)
            .and_then(|row| row.table("Value"))
            .and_then(|data| data.list("LevelInfos"));
        rows(list).filter_map(|row| {
            let level = row.i64("Key")?;
            let cost = row.table("Value")?.i64("NeedItemCount").unwrap_or(0);
            (level > 0 && cost >= 0).then_some((level, cost))
        })
    }

    pub fn upgrade_cost(&self, relic: &str, level: i64) -> Option<i64> {
        self.levels(relic)
            .find_map(|(key, cost)| (key == level).then_some(cost))
    }

    pub fn token_cap(&self) -> i64 {
        self.relics()
            .filter_map(|row| row.str("RelicId"))
            .flat_map(|id| self.levels(id))
            .fold(0_i64, |sum, (_, cost)| sum.saturating_add(cost))
    }

    pub fn milestones(&self) -> impl Iterator<Item = (&'a str, i64, Record<'a>)> {
        rows(self.detail.list("MileStoneList")).filter_map(|row| {
            Some((
                row.str("MileStoneId")?,
                row.i64("NeedPointCnt").unwrap_or(0),
                row.table("RewardItem")?,
            ))
        })
    }

    pub fn point_cap(&self) -> i64 {
        self.milestones()
            .map(|(_, points, _)| points)
            .max()
            .unwrap_or(0)
    }
}

pub(super) fn wave_rewards(package: &Package, drop: Record<'_>, first: bool) -> Vec<RewardBundle> {
    let field = if first {
        "FirstPassRewards"
    } else {
        "PassRewards"
    };
    let bundles = drop
        .list(field)
        .map(|list| RewardBundle::from_list(package, list));
    if let Some(bundles) = bundles.filter(|bundles| !bundles.is_empty()) {
        return bundles;
    }
    let drop_type = if first { 1 } else { 2 };
    rows(drop.list("DisplayDetailRewards"))
        .filter(|row| row.i64("DropType") == Some(drop_type))
        .filter_map(|row| {
            let id = row.str("Id")?;
            let count = row.i64("DropCount")?;
            let item_type = crate::grant::item_type_name(package, row.i64("Type").unwrap_or(0));
            (count > 0).then(|| RewardBundle::new(id, count, item_type))
        })
        .collect()
}
