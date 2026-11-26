use dtnext_data::{Package, Record};

use crate::grant::RewardBundle;

const TABLE: &str = "activity_table";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StageKind {
    Offense(i64),
    Hard,
    Defense,
}

pub(super) struct Season<'a> {
    pub id: &'a str,
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
    pub medal_group: Option<&'a str>,
    pub stages: Vec<(&'a str, StageKind)>,
    pub battle: Record<'a>,
    pub constants: Record<'a>,
}

pub(super) struct Defense<'a> {
    pub group: &'a str,
    pub start: i64,
    pub buff: &'a str,
    pub limit: usize,
    pub ordered_stages: Vec<&'a str>,
}

pub(super) struct Milestone<'a> {
    pub id: &'a str,
    pub points: i64,
    pub order: i64,
    pub available: i64,
    pub reward: RewardBundle,
}

fn entries<'a>(root: Record<'a>, field: &str) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    root.list(field).into_iter().flat_map(|list| {
        (0..list.len()).filter_map(move |index| {
            let row = list.table(index)?;
            Some((row.str("Key")?, row.table("Value")?))
        })
    })
}

fn entry<'a>(root: Record<'a>, field: &str, id: &str) -> Option<Record<'a>> {
    entries(root, field).find_map(|(key, row)| (key == id).then_some(row))
}

fn strings<'a>(row: Record<'a>, field: &str) -> impl Iterator<Item = &'a str> {
    row.list(field)
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.str(index)))
}

pub(super) fn seasons(package: &Package) -> impl Iterator<Item = Season<'_>> {
    package
        .root_record(TABLE, "clz_Torappu_ActivityTable")
        .and_then(|row| row.table("Activity"))
        .into_iter()
        .flat_map(|row| entries(row, "TypeActVecBreakV2Data"))
        .filter_map(|(id, battle)| {
            let basic = package.record(TABLE, "BasicInfo", id)?;
            let constants = battle.table("ConstData")?;
            let start = basic.i64("StartTime")?;
            let end = basic.i64("EndTime")?;
            let reward_end = basic.i64("RewardEndTime").unwrap_or(end);
            let stages = entries(battle, "OffenseStageDict")
                .filter_map(|(stage, row)| Some((stage, StageKind::Offense(row.i64("Level")?))))
                .chain(entries(battle, "HardStageDict").map(|(stage, _)| (stage, StageKind::Hard)))
                .chain(
                    entries(battle, "DefenseBasicDict")
                        .map(|(stage, _)| (stage, StageKind::Defense)),
                )
                .collect();
            Some(Season {
                id,
                start,
                end,
                reward_end,
                medal_group: basic.str("MedalGroupId").filter(|id| !id.is_empty()),
                stages,
                battle,
                constants,
            })
        })
}

pub(super) fn find_season<'a>(package: &'a Package, id: &str) -> Option<Season<'a>> {
    seasons(package).find(|season| season.id == id)
}

impl<'a> Season<'a> {
    pub fn kind(&self, stage: &str) -> Option<StageKind> {
        self.stages
            .iter()
            .find_map(|(id, kind)| (*id == stage).then_some(*kind))
    }

    pub fn defense(&self, stage: &str) -> Option<Defense<'a>> {
        let basic = entry(self.battle, "DefenseBasicDict", stage)?;
        let detail = entry(self.battle, "DefenseDetailDict", stage)?;
        let stage = basic.str("StageId")?;
        let (group, ordered_stages) = match basic.str("GroupId").filter(|id| !id.is_empty()) {
            Some(id) => {
                let group = entry(self.battle, "DefenseGroupDict", id)?;
                (id, strings(group, "OrderedStageList").collect())
            }
            None => (stage, vec![stage]),
        };
        Some(Defense {
            group,
            start: basic.i64("StartTs").unwrap_or(self.start),
            buff: detail.str("BuffId")?,
            limit: usize::try_from(detail.i64("DefenseCharLimit")?).ok()?,
            ordered_stages,
        })
    }

    pub fn buff_available_in(&self, stage: &str) -> bool {
        strings(self.battle, "SquadBuffAvailStageList").any(|id| id == stage)
    }

    pub fn buff_known(&self, id: &str) -> bool {
        entry(self.battle, "BattleBuffDict", id).is_some()
    }

    pub fn buff_limit(&self) -> usize {
        usize::try_from(self.constants.i64("DefenseEquipBuffLimit").unwrap_or(0)).unwrap_or(0)
    }

    pub fn points(&self, stage: &str, first: bool, now: i64) -> (i64, i64) {
        let Some(row) = entry(self.battle, "StageRewardDict", stage) else {
            return (0, 0);
        };
        let normal = row.i64("NormalRewardCnt").unwrap_or(0).max(0);
        let complete = row.i64("CompleteRewardCnt").unwrap_or(0).max(0);
        let limited = row
            .table("LimitReward")
            .filter(|limit| {
                limit.i64("StartTs").is_some_and(|start| now >= start)
                    && limit.i64("EndTs").is_some_and(|end| now <= end)
            })
            .and_then(|limit| limit.i64("RewardCnt"))
            .unwrap_or(0)
            .max(0);
        (
            normal.saturating_add(if first { complete } else { 0 }),
            if first { limited } else { 0 },
        )
    }

    pub fn milestones(&self, package: &Package) -> Vec<Milestone<'a>> {
        let mut milestones: Vec<_> = self
            .battle
            .list("MilestoneList")
            .into_iter()
            .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
            .filter_map(|row| {
                Some(Milestone {
                    id: row.str("MilestoneId")?,
                    points: row.i64("TokenNum")?,
                    order: row.i64("OrderId").unwrap_or(0),
                    available: row.i64("AvailTime").unwrap_or(self.start),
                    reward: RewardBundle::from_record(package, row.table("Reward")?),
                })
            })
            .collect();
        milestones.sort_by_key(|row| (row.order, row.id));
        milestones
    }
}
