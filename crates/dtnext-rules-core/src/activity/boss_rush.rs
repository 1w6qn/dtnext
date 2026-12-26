use dtnext_data::record::{rows, strings};
use crate::prelude::*;
use super::is_boss_rush;
use crate::reward::ITEM_TYPE_ENUM;
use crate::tables::ACTIVITY_TABLE as TABLE;

pub const TYPE: &str = "BOSS_RUSH";

pub struct Season<'a> {
    pub id: &'a str,
    pub detail: Record<'a>,
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}

fn details(package: &Package) -> impl Iterator<Item = Record<'_>> {
    rows(
        package
            .root(TABLE)
            .and_then(|root| root.table("Activity"))
            .and_then(|activity| activity.list("DefaultBossRushData")),
    )
}

pub fn seasons(package: &Package) -> impl Iterator<Item = Season<'_>> {
    details(package).filter_map(|row| {
        let id = row.str("Key")?;
        if !is_boss_rush(package, id) {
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

pub fn season<'a>(package: &'a Package, id: &str) -> Option<Season<'a>> {
    seasons(package).find(|season| season.id == id)
}

pub fn rewarding(package: &Package, id: &str, now: i64) -> bool {
    season(package, id).is_some_and(|season| season.rewarding(now))
}

pub fn fixed_team_chars(team: Option<Record<'_>>) -> impl Iterator<Item = &str> {
    strings(team.and_then(|team| team.list("CharIdList")))
}

impl<'a> Season<'a> {
    pub fn rewarding(&self, now: i64) -> bool {
        (self.start..=self.reward_end).contains(&now)
    }

    pub fn stage_ids(&self) -> impl Iterator<Item = &'a str> {
        rows(self.detail.list("StageAdditionDataMap")).filter_map(|row| row.str("Key"))
    }

    pub fn stage(&self, id: &str) -> Option<Record<'a>> {
        self.detail.dict_record("StageAdditionDataMap", id)
    }

    pub fn team(&self, id: &str) -> Option<Record<'a>> {
        self.detail.dict_record("TeamDataMap", id)
    }

    pub fn constants(&self) -> Option<Record<'a>> {
        self.detail.table("ConstData")
    }

    pub fn drops(&self, stage: &str) -> impl Iterator<Item = (i64, Record<'a>)> {
        let drops = self.detail.list("StageDropDataMap")
            .and_then(|list| list.find_by_str("Key", stage))
            .and_then(|row| row.list("Value"));
        rows(drops)
            .filter_map(|row| Some((row.i64("Key")?, row.table("Value")?)))
    }

    pub fn relics(&self) -> impl Iterator<Item = Record<'a>> {
        rows(self.detail.list("RelicList"))
    }

    fn levels(&self, relic: &str) -> impl Iterator<Item = (i64, i64)> + use<'a> {
        let list = self.detail.dict_record("RelicLevelInfoDataMap", relic)
            .and_then(|data| data.list("LevelInfos"));
        rows(list).filter_map(|row| {
            let level = row.i64("Key")?;
            let cost = row.table("Value")?.i64("NeedItemCount")?;
            (level > 0 && cost >= 0).then_some((level, cost))
        })
    }

    pub fn upgrade_cost(&self, relic: &str, level: i64) -> Option<i64> {
        self.levels(relic)
            .find_map(|(key, cost)| (key == level).then_some(cost))
    }

    pub fn unlock_relic(&self, state: &mut PlayerState, relic: &str) -> RuleResult {
        let path = ["activity", TYPE, self.id, "relic", "level", relic];
        if state.get_i64_or_zero(&path) <= 0 && self.upgrade_cost(relic, 1).is_some() {
            state.set_i64(&path, 1)?;
        }
        Ok(())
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
                row.i64("NeedPointCnt")?,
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

    pub fn add_mission_points(
        &self,
        state: &mut PlayerState,
        item_id: &str,
        points: i64,
    ) -> RuleResult {
        if self.constants().and_then(|row| row.str("MilestonePointId")) != Some(item_id) {
            return Ok(());
        }
        let path = ["activity", TYPE, self.id, "milestone", "point"];
        let previous = state.get_i64_or_zero(&path).max(0);
        let added = points.max(0).min(self.point_cap().saturating_sub(previous).max(0));
        if added > 0 {
            state.set_i64(&path, previous + added)?;
        }
        Ok(())
    }
}

pub fn wave_rewards(package: &Package, drop: Record<'_>, first: bool) -> RuleResult<Vec<RewardBundle>> {
    let field = if first {
        "FirstPassRewards"
    } else {
        "PassRewards"
    };
    let list = drop.list(field).or_internal("试炼之路波次奖励表缺失")?;
    if !list.is_empty() {
        return RewardBundle::from_list(package, list);
    }
    let drop_type = if first { 1 } else { 2 };
    let display = drop.list("DisplayDetailRewards").or_internal("试炼之路掉落展示表缺失")?;
    let mut rewards = Vec::new();
    for index in 0..display.len() {
        let row = display.table(index).or_internal("试炼之路掉落展示条目无效")?;
        if row.enum_value("DropType").or_internal("试炼之路掉落类型无效")? != drop_type {
            continue;
        }
        let count = row.require_i64("DropCount")?;
        if count > 0 {
            let id = row.nonempty_str("Id").or_internal("试炼之路掉落物品缺失")?;
            rewards.push(RewardBundle::new(id, count, row.require_enum("Type", ITEM_TYPE_ENUM)?));
        }
    }
    Ok(rewards)
}
