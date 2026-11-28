use std::collections::BTreeMap;

use dtnext_data::{List, Package, Record};

use crate::grant::RewardBundle;
use crate::RuleError;

pub(super) const ACTIVITY_TYPE: &str = "TYPE_ACT35SIDE";
const TABLE: &str = "activity_table";
const CLASS: &str = "clz_Torappu_ActivityTable";

pub(super) struct Activity {
    pub id: String,
    pub start_ts: i64,
    pub end_ts: i64,
    pub reward_end_ts: i64,
    pub is_replicate: bool,
    pub entry_requirement: String,
    pub campaign_stage: String,
    pub campaign_enemy_count: i64,
    pub card_max_level: i64,
    pub max_slots: i64,
    pub offers: usize,
    pub initial_slots: i64,
    pub bonus_material: String,
    pub challenges: BTreeMap<String, Challenge>,
    pub rounds: BTreeMap<String, Round>,
    pub tasks: BTreeMap<String, Task>,
    pub cards: BTreeMap<String, Card>,
    pub ratings: BTreeMap<String, i64>,
    pub milestones: Vec<Milestone>,
}

pub(super) struct Challenge {
    pub open_time: i64,
    pub prerequisite: Option<String>,
    pub pass_round: i64,
    pub first_clear_points: i64,
    pub round_ids: Vec<String>,
}

pub(super) struct Round {
    pub target: i64,
    pub random_material: bool,
    pub materials: BTreeMap<String, i64>,
    pub pass_coins: i64,
}

pub(super) struct Task {
    pub material: String,
    pub amount: i64,
    pub coins: i64,
}

pub(super) struct Card {
    pub rank: i64,
    pub levels: BTreeMap<i64, Recipe>,
}

pub(super) struct Recipe {
    pub inputs: BTreeMap<String, i64>,
    pub outputs: BTreeMap<String, i64>,
}

pub(super) struct Milestone {
    pub id: String,
    pub points: i64,
    pub reward: RewardBundle,
}

struct Schedule {
    start: i64,
    end: i64,
    reward_end: i64,
    is_replicate: bool,
}

pub(super) fn load(package: &Package, id: &str) -> Result<Activity, RuleError> {
    let schedule =
        schedule(package, id).ok_or_else(|| RuleError::bad_request("未知的宝石铭刻活动"))?;
    details(package)
        .find_map(|(key, row)| (key == id).then_some(row))
        .and_then(|row| read_activity(package, id, schedule, row))
        .ok_or_else(|| invalid_content(id))
}

pub(super) fn active(package: &Package, now: i64) -> Result<Option<Activity>, RuleError> {
    details(package)
        .filter_map(|(id, row)| {
            let schedule = schedule(package, id)?;
            (schedule.start..=schedule.reward_end)
                .contains(&now)
                .then_some((id, row, schedule))
        })
        .max_by_key(|(id, _, schedule)| (schedule.start, *id))
        .map(|(id, row, schedule)| {
            read_activity(package, id, schedule, row).ok_or_else(|| invalid_content(id))
        })
        .transpose()
}

fn schedule(package: &Package, id: &str) -> Option<Schedule> {
    let basic = package.record(TABLE, "BasicInfo", id)?;
    let activity_type = package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)?;
    let start = basic.i64("StartTime")?;
    let end = basic.i64("EndTime")?;
    let reward_end = basic.i64("RewardEndTime")?;
    (activity_type == ACTIVITY_TYPE
        && basic.str("Id") == Some(id)
        && start > 0
        && start <= end
        && end <= reward_end)
        .then_some(Schedule {
            start,
            end,
            reward_end,
            is_replicate: basic.bool("IsReplicate").unwrap_or_default(),
        })
}

fn details(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
    package
        .root_record(TABLE, CLASS)
        .and_then(|root| root.table("Activity"))
        .and_then(|activity| activity.list("TypeAct35SideData"))
        .into_iter()
        .flat_map(rows)
        .filter_map(|entry| {
            let entry = entry?;
            Some((entry.str("Key")?, entry.table("Value")?))
        })
}

pub(super) fn passed_courses(
    package: &Package,
    activity_id: &str,
    records: &serde_json::Map<String, serde_json::Value>,
) -> Option<i64> {
    let (_, activity) = details(package).find(|(id, _)| *id == activity_id)?;
    let courses = activity.list("ChallengeDataMap")?;
    Some(
        rows(courses)
            .flatten()
            .filter(|row| {
                let Some(best) = row
                    .str("Key")
                    .and_then(|id| records.get(id))
                    .and_then(serde_json::Value::as_i64)
                else {
                    return false;
                };
                row.table("Value")
                    .and_then(|course| positive(course, "PassRound"))
                    .is_some_and(|pass| best >= pass)
            })
            .count() as i64,
    )
}

fn read_activity(
    package: &Package,
    id: &str,
    schedule: Schedule,
    row: Record<'_>,
) -> Option<Activity> {
    let constants = row.table("ConstData")?;
    let challenges = dictionary(row, "ChallengeDataMap", read_challenge)?;
    let rounds = dictionary(row, "RoundDataMap", read_round)?;
    let mut milestones = rows(row.list("MileStoneList")?)
        .map(|entry| read_milestone(package, entry?))
        .collect::<Option<Vec<_>>>()?;
    milestones.sort_by(|a, b| (a.points, &a.id).cmp(&(b.points, &b.id)));

    if challenges.is_empty()
        || milestones.is_empty()
        || challenges.values().any(|challenge| {
            challenge
                .prerequisite
                .as_ref()
                .is_some_and(|id| !challenges.contains_key(id))
                || challenge
                    .round_ids
                    .iter()
                    .any(|id| !rounds.contains_key(id))
        })
    {
        return None;
    }

    let max_slots = positive(constants, "MaxSlotCnt")?;
    let initial_slots = positive(constants, "InitSlotCnt")?;
    if initial_slots > max_slots {
        return None;
    }
    Some(Activity {
        id: id.to_owned(),
        start_ts: schedule.start,
        end_ts: schedule.end,
        reward_end_ts: schedule.reward_end,
        is_replicate: schedule.is_replicate,
        entry_requirement: name(constants, "UnlockLevelId")?,
        campaign_stage: name(constants, "CampaignStageId")?,
        campaign_enemy_count: positive(constants, "CampaignEnemyCnt")?,
        card_max_level: positive(constants, "CardMaxLevel")?,
        max_slots,
        offers: usize::try_from(positive(constants, "CardRefreshNum")?).ok()?,
        initial_slots,
        bonus_material: name(constants, "BonusMaterialId")?,
        challenges,
        rounds,
        tasks: dictionary(row, "TaskDataMap", read_task)?,
        cards: dictionary(row, "CardDataMap", read_card)?,
        ratings: dictionary(row, "MaterialDataMap", |material| {
            positive(material, "MaterialRating")
        })?,
        milestones,
    })
}

fn read_challenge(row: Record<'_>) -> Option<Challenge> {
    let list = row.list("RoundIdList")?;
    let round_ids: Vec<_> = (0..list.len())
        .map(|index| {
            list.str(index)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
        .collect::<Option<_>>()?;
    let pass_round = positive(row, "PassRound")?;
    if usize::try_from(pass_round).ok()? > round_ids.len() {
        return None;
    }
    Some(Challenge {
        open_time: positive(row, "OpenTime")?,
        prerequisite: name(row, "PreposedChallengeId"),
        pass_round,
        first_clear_points: positive(row, "PassRoundScore")?,
        round_ids,
    })
}

fn read_round(row: Record<'_>) -> Option<Round> {
    let materials = match row.list("FixedMaterialList") {
        Some(list) => rows(list)
            .map(|entry| {
                let entry = entry?;
                Some((name(entry, "Key")?, entry.i64("Value").unwrap_or_default()))
            })
            .collect::<Option<_>>()?,
        None => BTreeMap::new(),
    };
    Some(Round {
        target: positive(row, "RoundPassRating")?,
        random_material: row.bool("IsMaterialRandom").unwrap_or_default(),
        materials,
        pass_coins: row.i64("PassRoundCoin").unwrap_or_default(),
    })
}

fn read_task(row: Record<'_>) -> Option<Task> {
    Some(Task {
        material: name(row, "MaterialId")?,
        amount: positive(row, "MaterialNum")?,
        coins: positive(row, "PassTaskCoin")?,
    })
}

fn read_card(row: Record<'_>) -> Option<Card> {
    let levels = rows(row.list("LevelDataList")?)
        .map(|level| {
            let level = level?;
            let recipe = Recipe {
                inputs: read_material_counts(level.list("InputMaterialList")?)?,
                outputs: read_material_counts(level.list("OutputMaterialList")?)?,
            };
            Some((positive(level, "CardLevel")?, recipe))
        })
        .collect::<Option<_>>()?;
    Some(Card {
        rank: positive(row, "Rank")?,
        levels,
    })
}

fn read_material_counts(list: List<'_>) -> Option<BTreeMap<String, i64>> {
    rows(list)
        .map(|entry| {
            let entry = entry?;
            Some((name(entry, "MaterialId")?, positive(entry, "Count")?))
        })
        .collect()
}

fn read_milestone(package: &Package, row: Record<'_>) -> Option<Milestone> {
    let reward = RewardBundle::from_record(package, row.table("RewardItem")?);
    if reward.id.is_empty() || reward.count <= 0 {
        return None;
    }
    Some(Milestone {
        id: name(row, "MileStoneId")?,
        points: positive(row, "NeedPointCnt")?,
        reward,
    })
}

fn dictionary<'a, T>(
    row: Record<'a>,
    field: &str,
    read: impl Fn(Record<'a>) -> Option<T>,
) -> Option<BTreeMap<String, T>> {
    rows(row.list(field)?)
        .map(|entry| {
            let entry = entry?;
            Some((name(entry, "Key")?, read(entry.table("Value")?)?))
        })
        .collect()
}

fn rows(list: List<'_>) -> impl Iterator<Item = Option<Record<'_>>> {
    (0..list.len()).map(move |index| list.table(index))
}

fn name(row: Record<'_>, field: &str) -> Option<String> {
    row.str(field)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn positive(row: Record<'_>, field: &str) -> Option<i64> {
    row.i64(field).filter(|value| *value > 0)
}

fn invalid_content(id: &str) -> RuleError {
    RuleError::internal(format!("宝石铭刻配置无效：{id}"))
}
