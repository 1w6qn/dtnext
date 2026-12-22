use dtnext_data::record::{key_values, strings};
use std::sync::Arc;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
use super::{Version, ORIGINAL_ACTIVITY};

mod original;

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
    data: SeasonData<'a>,
}

enum SeasonData<'a> {
    Original(Arc<OriginalSeason>),
    V2 {
        battle: Record<'a>,
        constants: Record<'a>,
        stages: Vec<(&'a str, StageKind)>,
    },
}

struct OriginalSeason {
    start: i64,
    end: i64,
    reward_end: i64,
    point_item: String,
    offense: Vec<OriginalOffense>,
    defense: Vec<OriginalDefense>,
    milestones: Vec<OriginalMilestone>,
}

pub(super) struct OriginalStage {
    pub id: String,
    pub start: i64,
    pub end: i64,
    pub prerequisites: Vec<(String, i64)>,
}

struct OriginalOffense {
    stage: OriginalStage,
    level: i64,
    first: i64,
    repeat: i64,
}

struct OriginalDefense {
    stage: OriginalStage,
    limit: usize,
    buff: String,
    first: i64,
}

struct OriginalMilestone {
    id: String,
    points: i64,
    available: i64,
    reward: RewardBundle,
}

fn original_season(package: &Package) -> Option<Season<'_>> {
    let cached = package.cached_projection(|| original::load(package).map(Arc::new));
    let data = Arc::clone(cached.as_ref().as_ref()?);
    Some(Season {
        id: ORIGINAL_ACTIVITY,
        start: data.start,
        end: data.end,
        reward_end: data.reward_end,
        medal_group: None,
        data: SeasonData::Original(data),
    })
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

fn entry<'a>(root: Record<'a>, field: &str, id: &str) -> Option<Record<'a>> {
    key_values(root.list(field)).find_map(|(key, row)| (key == id).then_some(row))
}

pub(super) fn seasons(package: &Package, refresh_at: Option<i64>) -> impl Iterator<Item = Season<'_>> {
    let v2 = package
        .root_record(TABLE, "clz_Torappu_ActivityTable")
        .and_then(|row| row.table("Activity"))
        .into_iter()
        .flat_map(|row| key_values(row.list("TypeActVecBreakV2Data")))
        .filter_map(move |(id, battle)| {
            if id == ORIGINAL_ACTIVITY {
                return None;
            }
            let basic = package.record(TABLE, "BasicInfo", id)?;
            let constants = battle.table("ConstData")?;
            let start = basic.i64("StartTime")?;
            let end = basic.i64("EndTime")?;
            let reward_end = basic.i64("RewardEndTime").unwrap_or(end);
            if refresh_at.is_some_and(|now| !(start..=reward_end).contains(&now)) {
                return None;
            }
            let stages = key_values(battle.list("OffenseStageDict"))
                .filter_map(|(stage, row)| Some((stage, StageKind::Offense(row.i64("Level")?))))
                .chain(key_values(battle.list("HardStageDict")).map(|(stage, _)| (stage, StageKind::Hard)))
                .chain(
                    key_values(battle.list("DefenseBasicDict"))
                        .map(|(stage, _)| (stage, StageKind::Defense)),
                )
                .collect();
            Some(Season {
                id,
                start,
                end,
                reward_end,
                medal_group: basic.nonempty_str("MedalGroupId"),
                data: SeasonData::V2 { battle, constants, stages },
            })
        });
    original_season(package).into_iter().chain(v2)
}

pub(super) fn find_season<'a>(package: &'a Package, id: &str) -> Option<Season<'a>> {
    seasons(package, None).find(|season| season.id == id)
}

impl<'a> Season<'a> {
    pub fn version(&self) -> Version {
        match &self.data {
            SeasonData::Original(_) => Version::Original,
            SeasonData::V2 { .. } => Version::V2,
        }
    }

    pub fn original_stage(&self, id: &str) -> Option<&OriginalStage> {
        let SeasonData::Original(data) = &self.data else {
            return None;
        };
        data.offense
            .iter()
            .map(|row| &row.stage)
            .chain(data.defense.iter().map(|row| &row.stage))
            .find(|stage| stage.id == id)
    }

    pub fn original_point_item(&self) -> Option<&str> {
        match &self.data {
            SeasonData::Original(data) => Some(&data.point_item),
            SeasonData::V2 { .. } => None,
        }
    }

    pub fn stages(&self) -> impl Iterator<Item = (&str, StageKind)> {
        let (offense, defense, v2): (&[_], &[_], &[_]) = match &self.data {
            SeasonData::Original(data) => (&data.offense, &data.defense, &[]),
            SeasonData::V2 { stages, .. } => (&[], &[], stages),
        };
        offense.iter().map(|row| (row.stage.id.as_str(), StageKind::Offense(row.level)))
            .chain(defense.iter().map(|row| (row.stage.id.as_str(), StageKind::Defense)))
            .chain(v2.iter().copied())
    }

    pub fn kind(&self, stage: &str) -> Option<StageKind> {
        self.stages().find_map(|(id, kind)| (id == stage).then_some(kind))
    }

    pub fn defense(&self, stage: &str) -> Option<Defense<'_>> {
        let battle = match &self.data {
            SeasonData::Original(data) => {
                let row = data.defense.iter().find(|row| row.stage.id == stage)?;
                return Some(Defense {
                    group: &row.stage.id,
                    start: row.stage.start,
                    buff: &row.buff,
                    limit: row.limit,
                    ordered_stages: vec![&row.stage.id],
                });
            }
            SeasonData::V2 { battle, .. } => *battle,
        };
        let basic = entry(battle, "DefenseBasicDict", stage)?;
        let detail = entry(battle, "DefenseDetailDict", stage)?;
        let stage = basic.str("StageId")?;
        let (group, ordered_stages) = match basic.nonempty_str("GroupId") {
            Some(id) => {
                let group = entry(battle, "DefenseGroupDict", id)?;
                (id, strings(group.list("OrderedStageList")).collect())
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
        match &self.data {
            SeasonData::Original(_) => matches!(self.kind(stage), Some(StageKind::Offense(_))),
            SeasonData::V2 { battle, .. } => {
                strings(battle.list("SquadBuffAvailStageList")).any(|id| id == stage)
            }
        }
    }

    pub fn buff_known(&self, id: &str) -> bool {
        match &self.data {
            SeasonData::Original(data) => data.defense.iter().any(|row| row.buff == id),
            SeasonData::V2 { battle, .. } => entry(*battle, "BattleBuffDict", id).is_some(),
        }
    }

    pub fn buff_limit(&self) -> usize {
        match &self.data {
            SeasonData::Original(data) => data.defense.len(),
            SeasonData::V2 { constants, .. } => {
                usize::try_from(constants.i64_or_zero("DefenseEquipBuffLimit")).unwrap_or(0)
            }
        }
    }

    pub fn points(&self, stage: &str, first: bool, now: i64) -> (i64, i64) {
        let battle = match &self.data {
            SeasonData::Original(data) => {
                let points = data
                    .offense
                    .iter()
                    .find(|row| row.stage.id == stage)
                    .map(|row| row.repeat + if first { row.first } else { 0 })
                    .or_else(|| {
                        data.defense
                            .iter()
                            .find(|row| row.stage.id == stage)
                            .map(|row| if first { row.first } else { 0 })
                    });
                return (points.unwrap_or_default(), 0);
            }
            SeasonData::V2 { battle, .. } => *battle,
        };
        let row = some_or!(entry(battle, "StageRewardDict", stage), return (0, 0));
        let normal = row.i64_or_zero("NormalRewardCnt").max(0);
        let complete = row.i64_or_zero("CompleteRewardCnt").max(0);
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

    pub fn milestones(&self, package: &Package) -> Vec<Milestone<'_>> {
        let battle = match &self.data {
            SeasonData::Original(data) => {
                return data
                    .milestones
                    .iter()
                    .enumerate()
                    .map(|(index, row)| Milestone {
                        id: &row.id,
                        points: row.points,
                        order: index as i64,
                        available: row.available,
                        reward: row.reward.clone(),
                    })
                    .collect();
            }
            SeasonData::V2 { battle, .. } => *battle,
        };
        let mut milestones: Vec<_> = battle.records("MilestoneList")
            .filter_map(|row| {
                Some(Milestone {
                    id: row.str("MilestoneId")?,
                    points: row.i64("TokenNum")?,
                    order: row.i64_or_zero("OrderId"),
                    available: row.i64("AvailTime").unwrap_or(self.start),
                    reward: RewardBundle::from_record(package, row.table("Reward")?),
                })
            })
            .collect();
        milestones.sort_by_key(|row| (row.order, row.id));
        milestones
    }
}
