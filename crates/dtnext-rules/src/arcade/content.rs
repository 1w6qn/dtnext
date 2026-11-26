use std::collections::BTreeMap;

use dtnext_data::{Package, Record};

use crate::grant::{item_type_name, RewardBundle};
use crate::RuleError;

pub(super) const TYPE: &str = "ARCADE";
const TABLE: &str = "activity_table";
const CLASS: &str = "clz_Torappu_ActivityTable";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Rank {
    B,
    A,
    S,
    SS,
    Sss,
}

impl Rank {
    fn from_number(value: i64) -> Option<Self> {
        Some(match value {
            0 => Self::B,
            1 => Self::A,
            2 => Self::S,
            3 => Self::SS,
            4 => Self::Sss,
            _ => return None,
        })
    }

    fn from_name(value: &str) -> Option<Self> {
        Some(match value {
            "B" => Self::B,
            "A" => Self::A,
            "S" => Self::S,
            "SS" => Self::SS,
            "SSS" => Self::Sss,
            _ => return None,
        })
    }
}

pub(super) struct Level {
    rank: Rank,
    score: i64,
    points: i64,
}

pub(super) struct Stage {
    pub zone_id: String,
    pub max_slots: usize,
    max_reward_rank: Rank,
    levels: Vec<Level>,
}

impl Stage {
    pub fn ranks_up_to(&self, score: i64) -> Rank {
        self.levels
            .iter()
            .filter(|level| score >= level.score)
            .map(|level| level.rank)
            .max()
            .unwrap_or(Rank::B)
    }

    pub fn points_between(&self, before: i64, after: i64) -> i64 {
        self.levels
            .iter()
            .filter(|level| {
                level.rank <= self.max_reward_rank && before < level.score && after >= level.score
            })
            .map(|level| level.points.max(0))
            .sum()
    }
}

pub(super) struct Zone {
    pub start: i64,
    pub end: i64,
    pub stages: Vec<String>,
}

pub(super) enum BadgeGoal {
    Token(i64),
    FirstStage(Rank),
    AllStages(Rank),
    TotalScore(i64),
}

pub(super) struct BadgeTier {
    pub id: String,
    pub goal: BadgeGoal,
}

pub(super) struct Badge {
    pub id: String,
    pub zone_id: Option<String>,
    pub tiers: Vec<BadgeTier>,
}

pub(super) struct Milestone {
    pub id: String,
    pub points: i64,
    pub reward: RewardBundle,
}

pub(super) struct Schedule {
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}

pub(super) struct Activity {
    pub schedule: Schedule,
    pub score_limit: i64,
    pub unlock_rank: Rank,
    pub zones: BTreeMap<String, Zone>,
    pub stages: BTreeMap<String, Stage>,
    pub badges: Vec<Badge>,
    pub milestones: Vec<Milestone>,
}

impl Activity {
    pub fn max_points(&self) -> i64 {
        self.milestones
            .last()
            .map_or(0, |milestone| milestone.points)
    }
}

pub(super) fn schedule(package: &Package, id: &str) -> Option<Schedule> {
    let basic = package.record(TABLE, "BasicInfo", id)?;
    let activity_type = package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)?;
    let start = basic.i64("StartTime")?;
    let end = basic.i64("EndTime")?;
    let reward_end = basic.i64("RewardEndTime")?;
    (activity_type == TYPE
        && basic.str("Id") == Some(id)
        && start > 0
        && start <= end
        && end <= reward_end)
        .then_some(Schedule {
            start,
            end,
            reward_end,
        })
}

pub(super) fn details(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
    package
        .root_record(TABLE, CLASS)
        .and_then(|root| root.table("Activity"))
        .into_iter()
        .flat_map(|activity| dictionary(activity, "TypeActArcadeData"))
}

fn dictionary<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    record.list(field).into_iter().flat_map(|list| {
        (0..list.len()).filter_map(move |index| {
            let entry = list.table(index)?;
            Some((entry.str("Key")?, entry.table("Value")?))
        })
    })
}

pub(super) fn load(package: &Package, id: &str) -> Result<Activity, RuleError> {
    let schedule =
        schedule(package, id).ok_or_else(|| RuleError::bad_request("未知的视相博物馆活动"))?;
    let config = details(package)
        .find_map(|(key, record)| (key == id).then_some(record))
        .and_then(|data| read_activity(package, schedule, data));
    config.ok_or_else(|| RuleError::internal(format!("视相博物馆配置无效：{id}")))
}

fn read_activity(package: &Package, schedule: Schedule, data: Record<'_>) -> Option<Activity> {
    let constants = data.table("ConstData")?;
    let score_limit = constants.i64("StageScoreDisplayLimit")?;
    let unlock_rank = Rank::from_name(constants.str("RankUnlockNextStage")?)?;
    let zones: BTreeMap<_, _> = dictionary(data, "ZoneAdditionalDataDict")
        .map(|(id, row)| Some((id.to_owned(), read_zone(row)?)))
        .collect::<Option<_>>()?;
    let stages: BTreeMap<_, _> = dictionary(data, "StageAdditionDataDict")
        .map(|(id, row)| Some((id.to_owned(), read_stage(row)?)))
        .collect::<Option<_>>()?;
    let stages_match_zones = zones.iter().all(|(zone_id, zone)| {
        zone.stages.iter().all(|id| {
            stages
                .get(id)
                .is_some_and(|stage| stage.zone_id == *zone_id)
        })
    }) && stages.iter().all(|(id, stage)| {
        zones
            .get(&stage.zone_id)
            .is_some_and(|zone| zone.stages.contains(id))
    });
    let badges: Vec<_> = dictionary(data, "BadgeDataDict")
        .map(|(id, row)| read_badge(id, row))
        .collect::<Option<_>>()?;
    if score_limit <= 0 || stages.is_empty() || !stages_match_zones || badges.is_empty() {
        return None;
    }
    let list = data.list("MilestoneList")?;
    let mut milestones: Vec<_> = (0..list.len())
        .map(|index| {
            let row = list.table(index)?;
            let bundle = row.table("Reward")?;
            let id = bundle.str("Id")?.to_owned();
            let count = bundle.i64("Count")?;
            if id.is_empty() || count <= 0 {
                return None;
            }
            let reward = RewardBundle::new(id, count, item_type_name(package, bundle.i64("Type")?));
            Some(Milestone {
                id: row.str("MileStoneId")?.to_owned(),
                points: row.i64("NeedPointCnt")?,
                reward,
            })
        })
        .collect::<Option<_>>()?;
    milestones.sort_by(|a, b| (a.points, &a.id).cmp(&(b.points, &b.id)));
    if milestones.is_empty() {
        return None;
    }
    Some(Activity {
        schedule,
        score_limit,
        unlock_rank,
        zones,
        stages,
        badges,
        milestones,
    })
}

fn read_zone(row: Record<'_>) -> Option<Zone> {
    let stages = row.list("Stages")?;
    Some(Zone {
        start: row.i64("StartTs")?,
        end: row.i64("EndTs")?,
        stages: (0..stages.len())
            .map(|index| stages.str(index).map(str::to_owned))
            .collect::<Option<_>>()?,
    })
}

fn read_stage(row: Record<'_>) -> Option<Stage> {
    let rewards = row.table("RankRewardData")?;
    let levels = rewards.list("RankRewardLevelDatas")?;
    Some(Stage {
        zone_id: row.str("ZoneId")?.to_owned(),
        max_slots: usize::try_from(row.i64("MaxSlot")?).ok()?,
        max_reward_rank: Rank::from_number(rewards.i64("MaxRewardRank")?)?,
        levels: (0..levels.len())
            .map(|index| {
                let level = levels.table(index)?;
                Some(Level {
                    rank: Rank::from_number(level.i64("Rank")?)?,
                    score: level.i64("RankScore")?,
                    points: level.i64("CoinCnt")?,
                })
            })
            .collect::<Option<_>>()?,
    })
}

fn read_badge(id: &str, row: Record<'_>) -> Option<Badge> {
    let badge_type = row.i64("BadgeType").unwrap_or(0); // COMMON 是 FlatBuffers 默认值。
    let mut tiers: Vec<_> = dictionary(row, "Tiers")
        .map(|(tier_id, row)| {
            // 这两期的活动表将珐琅解锁条件保存在 UnlockDesc 中，RuneData 存放解锁后的增益。
            let condition = row.str("UnlockDesc")?;
            let goal = match badge_type {
                0 => BadgeGoal::Token(condition_number(condition)?),
                1 => {
                    let rank = condition.split_once("达到")?.1.split_once("得分评级")?.0;
                    let rank = Rank::from_name(rank)?;
                    if condition.contains("第一关") {
                        BadgeGoal::FirstStage(rank)
                    } else if condition.contains("所有关卡") {
                        BadgeGoal::AllStages(rank)
                    } else {
                        return None;
                    }
                }
                2 => BadgeGoal::TotalScore(condition_number(condition)?),
                _ => return None,
            };
            Some((
                row.i64("SortId")?,
                BadgeTier {
                    id: tier_id.to_owned(),
                    goal,
                },
            ))
        })
        .collect::<Option<_>>()?;
    tiers.sort_by(|a, b| (a.0, &a.1.id).cmp(&(b.0, &b.1.id)));
    Some(Badge {
        id: id.to_owned(),
        zone_id: row
            .str("ScoreZone")
            .filter(|zone| !zone.is_empty())
            .map(str::to_owned),
        tiers: tiers.into_iter().map(|(_, tier)| tier).collect(),
    })
}

fn condition_number(condition: &str) -> Option<i64> {
    condition
        .split(|ch: char| !ch.is_ascii_digit())
        .find(|part| !part.is_empty())?
        .parse()
        .ok()
}
