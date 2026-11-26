use std::collections::BTreeMap;

use dtnext_data::{List, Package, Record};

use crate::grant::RewardBundle;
use crate::item::ITEM_TYPE_ENUM;
use crate::RuleError;

const TABLE: &str = "activity_table";
const CLASS: &str = "clz_Torappu_ActivityTable";
const ACTIVITY_TYPE: &str = "TYPE_ACT44SIDE";
const BEGINNER_CUSTOMER: &str = "citizen_beginner";

pub(super) struct Activity {
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
    pub entry_stage: String,
    pub token_id: String,
    pub token_cost: i64,
    pub patience_dialogue_round: i64,
    pub beginner_dialogue_round: i64,
    pub success_multiplier: i64,
    pub customers: Vec<String>,
    pub special_customers: Vec<String>,
    pub tags: Vec<String>,
    pub special_tag: String,
    pub choices: BTreeMap<String, Choice>,
    pub news: Vec<String>,
    pub customer_lines: Vec<String>,
    pub keeper_lines: Vec<String>,
    pub milestones: Vec<Milestone>,
}

pub(super) struct Choice {
    pub trust: i64,
    pub attention: i64,
    pub patience: i64,
}

pub(super) struct Milestone {
    pub id: String,
    pub points: i64,
    pub reward: RewardBundle,
}

pub(super) fn load(package: &Package, id: &str) -> Result<Activity, RuleError> {
    let schedule =
        schedule(package, id).ok_or_else(|| RuleError::bad_request("未知的相谈室·御影活动"))?;
    detail(package, id)
        .and_then(|row| read_activity(package, schedule, row))
        .ok_or_else(|| RuleError::bad_request(format!("相谈室·御影活动配置无效：{id}")))
}

pub(super) fn active_id(package: &Package, now: i64) -> Option<&str> {
    details(package)
        .filter_map(|(id, _)| {
            let (start, _, reward_end) = schedule(package, id)?;
            (start..=reward_end).contains(&now).then_some((start, id))
        })
        .max()
        .map(|(_, id)| id)
}

pub(super) fn is_activity(package: &Package, id: &str) -> bool {
    schedule(package, id).is_some() && detail(package, id).is_some()
}

pub(super) fn token<'a>(package: &'a Package, id: &str) -> Option<(&'a str, String)> {
    let constants = detail(package, id)?.table("ConstData")?;
    let (id, item_type) = token_fields(package, constants)?;
    Some((id, item_type.to_owned()))
}

pub(super) fn repeat_reward(
    package: &Package,
    activity_id: &str,
    item_id: &str,
) -> Option<RewardBundle> {
    let replication = package.record("replicate_table", "Replications", activity_id)?;
    let entries = replication.list("ReplicateList")?;
    tables(entries).flatten().find_map(|entry| {
        let item = entry.table("Item")?;
        if item.str("Id") != Some(item_id) {
            return None;
        }
        let mut reward = read_reward(package, entry.table("ReplicateTokenItem")?)?;
        if reward.id != "REP_COIN" || reward.item_type != "REP_COIN" {
            return None;
        }
        reward.count = reward.count.checked_mul(positive(item, "Count")?)?;
        Some(reward)
    })
}

fn schedule(package: &Package, id: &str) -> Option<(i64, i64, i64)> {
    let info = package.record(TABLE, "BasicInfo", id)?;
    let activity_type = package.enum_name("enum__Torappu_ActivityType", info.i64("Type")?)?;
    let start = info.i64("StartTime")?;
    let end = info.i64("EndTime")?;
    let reward_end = info.i64("RewardEndTime")?;
    (activity_type == ACTIVITY_TYPE
        && info.str("Id") == Some(id)
        && start > 0
        && start <= end
        && end <= reward_end)
        .then_some((start, end, reward_end))
}

fn details(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
    package
        .root_record(TABLE, CLASS)
        .and_then(|root| root.table("Activity"))
        .and_then(|activity| activity.list("TypeAct44SideData"))
        .into_iter()
        .flat_map(tables)
        .flatten()
        .filter_map(|entry| Some((entry.str("Key")?, entry.table("Value")?)))
}

fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    details(package).find_map(|(key, row)| (key == id).then_some(row))
}

fn read_activity(
    package: &Package,
    (start, end, reward_end): (i64, i64, i64),
    row: Record<'_>,
) -> Option<Activity> {
    let constants = row.table("ConstData")?;
    let (token_id, _) = token_fields(package, constants)?;
    let (mut customers, known_specials) = categories(row.list("CustomerDataMap")?)?;
    let (tags, special_tags) = categories(row.list("TagDataMap")?)?;
    let [special_tag] = special_tags.try_into().ok()?;
    let special_list = constants.list("SpecialCustomerListId")?;
    let special_customers: Vec<String> = (0..special_list.len())
        .map(|index| special_list.str(index).map(str::to_owned))
        .collect::<Option<_>>()?;
    let choices = tables(row.list("ChoiceDataMap")?)
        .map(|entry| {
            let entry = entry?;
            let value = entry.table("Value")?;
            Some((
                nonempty(entry, "Key")?.to_owned(),
                Choice {
                    trust: value.i64("TrustValue").unwrap_or_default(),
                    attention: value.i64("AttentionValue").unwrap_or_default(),
                    patience: positive(value, "PatienceValue")?,
                },
            ))
        })
        .collect::<Option<BTreeMap<_, _>>>()?;
    let mut milestones = tables(row.list("MileStoneList")?)
        .map(|milestone| {
            let milestone = milestone?;
            Some(Milestone {
                id: nonempty(milestone, "MileStoneId")?.to_owned(),
                points: positive(milestone, "NeedPointCnt")?,
                reward: read_reward(package, milestone.table("RewardItem")?)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let news = keys(row.list("NewsDataMap")?)?;
    let customer_lines = keys(row.list("CustomerDialogMap")?)?;
    let keeper_lines = keys(row.list("KeeperDialogMap")?)?;
    if !customers.iter().any(|id| id == BEGINNER_CUSTOMER)
        || special_customers.is_empty()
        || special_customers
            .iter()
            .any(|id| !known_specials.contains(id))
        || tags.is_empty()
        || choices.len() < 2
        || news.is_empty()
        || customer_lines.is_empty()
        || keeper_lines.is_empty()
        || milestones.is_empty()
    {
        return None;
    }
    customers.retain(|id| id != BEGINNER_CUSTOMER);
    if customers.is_empty() {
        return None;
    }
    milestones.sort_by(|a, b| (a.points, &a.id).cmp(&(b.points, &b.id)));

    Some(Activity {
        start,
        end,
        reward_end,
        entry_stage: nonempty(constants, "InformantUnlockStageId")?.to_owned(),
        token_id: token_id.to_owned(),
        token_cost: positive(constants, "InformantItemCount")?,
        patience_dialogue_round: positive(constants, "PatienceRCRoundNum")?,
        beginner_dialogue_round: positive(constants, "BeginnerPatienceRCRoundNum")?,
        success_multiplier: positive(constants, "ForCountBigSuccess")?,
        customers,
        special_customers,
        tags,
        special_tag,
        choices,
        news,
        customer_lines,
        keeper_lines,
        milestones,
    })
}

fn token_fields<'a>(package: &'a Package, constants: Record<'a>) -> Option<(&'a str, &'a str)> {
    Some((
        nonempty(constants, "InformantItemId")?,
        package.enum_name(ITEM_TYPE_ENUM, constants.i64("InformantItemType")?)?,
    ))
}

fn read_reward(package: &Package, row: Record<'_>) -> Option<RewardBundle> {
    Some(RewardBundle::new(
        nonempty(row, "Id")?,
        positive(row, "Count")?,
        package.enum_name(ITEM_TYPE_ENUM, row.i64("Type").unwrap_or_default())?,
    ))
}

fn categories(list: List<'_>) -> Option<(Vec<String>, Vec<String>)> {
    let mut regular = Vec::new();
    let mut special = Vec::new();
    for entry in tables(list) {
        let entry = entry?;
        let value = entry.table("Value")?;
        let id = nonempty(entry, "Key")?;
        if value.str("Id") != Some(id) {
            return None;
        }
        let category = if value.bool("IsSp").unwrap_or_default() {
            &mut special
        } else {
            &mut regular
        };
        category.push(id.to_owned());
    }
    Some((regular, special))
}

fn keys(list: List<'_>) -> Option<Vec<String>> {
    tables(list)
        .map(|entry| nonempty(entry?, "Key").map(str::to_owned))
        .collect()
}

fn tables(list: List<'_>) -> impl Iterator<Item = Option<Record<'_>>> {
    (0..list.len()).map(move |index| list.table(index))
}

fn positive(row: Record<'_>, field: &str) -> Option<i64> {
    row.i64(field).filter(|value| *value > 0)
}

fn nonempty<'a>(row: Record<'a>, field: &str) -> Option<&'a str> {
    row.str(field).filter(|value| !value.is_empty())
}
