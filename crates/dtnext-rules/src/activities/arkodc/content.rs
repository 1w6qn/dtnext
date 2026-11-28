use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{List, Package, Record};

use crate::grant::RewardBundle;

const ACTIVITY_TABLE: &str = "activity_table";
const ARKVENT_TABLE: &str = "arkvent_table";

pub(super) struct Activity {
    pub(super) id: String,
    pub(super) topic_id: String,
    pub(super) entry_stage_id: String,
    pub(super) update_stage_id: Option<String>,
    pub(super) battle_stage_ids: Vec<String>,
    pub(super) campaign_stage_id: String,
    pub(super) campaign_enemy_count: i64,
    pub(super) coin_id: String,
    pub(super) start_ts: i64,
    pub(super) end_ts: i64,
    pub(super) reward_end_ts: i64,
}

impl Activity {
    pub(super) fn load(package: &Package, id: &str) -> Option<Self> {
        let basic = package.record(ACTIVITY_TABLE, "BasicInfo", id)?;
        let activity_type = package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)?;
        let start_ts = basic.i64("StartTime")?;
        let end_ts = basic.i64("EndTime")?;
        let reward_end_ts = basic.i64("RewardEndTime")?;
        if activity_type != "TYPE_ACT53SIDE"
            || start_ts <= 0
            || start_ts > end_ts
            || end_ts > reward_end_ts
        {
            return None;
        }

        let activities = package
            .root_record(ACTIVITY_TABLE, "clz_Torappu_ActivityTable")?
            .table("Activity")?
            .list("TypeAct53SideData")?;
        let detail = entries(activities)
            .find(|entry| entry.str("Key") == Some(id))?
            .table("Value")?;
        let constants = detail.table("ConstData")?;
        let update_stage_id = package
            .record(ACTIVITY_TABLE, "DynEntrySwitchData", id)
            .and_then(|data| data.list("EntryAnimationInfo"))
            .and_then(|animations| {
                entries(animations)
                    .filter_map(|entry| entry.table("Value"))
                    .find_map(|animation| animation.str("StageId").map(str::to_owned))
            });

        Some(Self {
            id: id.to_owned(),
            topic_id: constants.str("ArkOdcTopicId")?.to_owned(),
            entry_stage_id: constants.str("ArkOdcUnlockStageId")?.to_owned(),
            update_stage_id,
            battle_stage_ids: strings(detail.list("ActOdcStageIdList")?).collect(),
            campaign_stage_id: constants.str("CampaignStageId")?.to_owned(),
            campaign_enemy_count: constants.i64("CampaignEnemyCnt")?,
            coin_id: constants.str("CoinItemId")?.to_owned(),
            start_ts,
            end_ts,
            reward_end_ts,
        })
    }
}

pub(super) struct Content {
    pub(super) reset_ids: BTreeSet<String>,
    pub(super) variables: BTreeSet<String>,
    pub(super) actors: BTreeMap<String, Actor>,
    pub(super) rewards: BTreeMap<String, Vec<RewardBundle>>,
}

impl Content {
    pub(super) fn load(package: &Package, topic_id: &str) -> Option<Self> {
        let basic = package.record(ARKVENT_TABLE, "OdcDataMap", topic_id)?;
        let world = package.record(ARKVENT_TABLE, "ArkventDataMap", topic_id)?;
        let constants = basic.table("ConstData")?;
        let task = world.table("TaskData")?;
        let rewards = entries(basic.list("RewardGroups")?)
            .map(|entry| {
                Some((
                    entry.str("Key")?.to_owned(),
                    RewardBundle::from_list(package, entry.list("Value")?),
                ))
            })
            .collect::<Option<_>>()?;
        let actors = entries(task.list("ActorData")?)
            .map(|entry| {
                Some((
                    entry.str("Key")?.to_owned(),
                    Actor::read(entry.table("Value")?)?,
                ))
            })
            .collect::<Option<_>>()?;

        Some(Self {
            reset_ids: strings(constants.list("ResetExpIds")?).collect(),
            variables: strings(task.list("VarSeqData")?).collect(),
            actors,
            rewards,
        })
    }
}

pub(super) struct Actor {
    pub(super) conditions: Vec<Condition>,
    pub(super) operations: BTreeMap<i64, Vec<Operation>>,
}

impl Actor {
    fn read(record: Record<'_>) -> Option<Self> {
        let conditions = record
            .list("ActorShowCondition")
            .into_iter()
            .flat_map(entries)
            .map(Condition::read)
            .collect::<Option<_>>()?;
        let operations = record
            .list("ActorTriggerOperations")
            .into_iter()
            .flat_map(entries)
            .map(|group| {
                let operations = entries(group.list("Value")?)
                    .map(Operation::read)
                    .collect::<Option<_>>()?;
                Some((group.str("Key")?.parse().ok()?, operations))
            })
            .collect::<Option<_>>()?;

        Some(Self {
            conditions,
            operations,
        })
    }
}

pub(super) struct Condition {
    pub(super) kind: String,
    pub(super) keys: Vec<String>,
    pub(super) comparison: i64,
    pub(super) value: i64,
}

impl Condition {
    fn read(record: Record<'_>) -> Option<Self> {
        Some(Self {
            kind: record.str("ConditionType")?.to_owned(),
            keys: strings(record.list("VarSeqList")?).collect(),
            comparison: record.i64("Type")?,
            value: record.i64("Value").unwrap_or_default(),
        })
    }

    pub(super) fn matches(&self, value: i64) -> bool {
        match self.comparison {
            1 => value > self.value,
            2 => value >= self.value,
            3 => value == self.value,
            4 => value != self.value,
            5 => value <= self.value,
            6 => value < self.value,
            _ => false,
        }
    }
}

pub(super) struct Operation {
    pub(super) id: Option<String>,
    pub(super) template: String,
    pub(super) params: BTreeMap<String, String>,
}

impl Operation {
    fn read(record: Record<'_>) -> Option<Self> {
        let params = record
            .list("OperationParams")
            .into_iter()
            .flat_map(entries)
            .map(|entry| Some((entry.str("Key")?.to_owned(), entry.str("Value")?.to_owned())))
            .collect::<Option<_>>()?;

        Some(Self {
            id: record.str("OperationId").map(str::to_owned),
            template: record.str("OperationTemplate")?.to_owned(),
            params,
        })
    }
}

fn entries(list: List<'_>) -> impl Iterator<Item = Record<'_>> {
    (0..list.len()).filter_map(move |index| list.table(index))
}

fn strings(list: List<'_>) -> impl Iterator<Item = String> + '_ {
    (0..list.len()).filter_map(move |index| list.str(index).map(str::to_owned))
}
