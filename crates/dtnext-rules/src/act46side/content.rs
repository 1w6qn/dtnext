use dtnext_data::{List, Package, Record};

use crate::grant::RewardBundle;
use crate::RuleError;

pub(super) const ACTIVITY_TYPE: &str = "TYPE_ACT46SIDE";
const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";

pub(super) struct Activity {
    pub id: String,
    pub start_ts: i64,
    pub end_ts: i64,
    pub reward_end_ts: i64,
    pub entry_requirement: String,
    pub combo_task_progress_count: i64,
    pub stages: Vec<Stage>,
}

impl Activity {
    pub(super) fn stage(&self, id: &str) -> Option<&Stage> {
        self.stages.iter().find(|stage| stage.id == id)
    }
}

pub(super) struct Stage {
    pub id: String,
    pub sort_id: i64,
    pub start_ts: i64,
    pub max_turn: i64,
    pub task_required_amount: i64,
    pub rewards: Vec<RewardBundle>,
    pub buff_ids: Vec<String>,
    pub node_icon_style_indices: Vec<i64>,
    pub resource_ids: Vec<String>,
}

pub(super) fn load(package: &Package, id: &str) -> Result<Activity, RuleError> {
    let basic = basic_info(package, id)
        .ok_or_else(|| RuleError::bad_request(format!("unknown Act46Side activity: {id}")))?;
    let detail = details(package)
        .and_then(|list| {
            (0..list.len())
                .filter_map(|index| list.table(index))
                .find(|entry| entry.str("Key") == Some(id))
        })
        .and_then(|entry| entry.table("Value"))
        .ok_or_else(|| invalid_content(id))?;
    read_activity(package, id, basic, detail).ok_or_else(|| invalid_content(id))
}

pub(super) fn active(package: &Package, now: i64) -> Result<Option<Activity>, RuleError> {
    let Some(details) = details(package) else {
        return Ok(None);
    };
    let mut selected = None;
    for index in 0..details.len() {
        let entry = details
            .table(index)
            .ok_or_else(|| invalid_content(ACTIVITY_TYPE))?;
        let id = entry
            .str("Key")
            .ok_or_else(|| invalid_content(ACTIVITY_TYPE))?;
        let basic = basic_info(package, id).ok_or_else(|| invalid_content(id))?;
        let (start, end, _) = activity_times(basic).ok_or_else(|| invalid_content(id))?;
        if (start..=end).contains(&now)
            && selected
                .is_none_or(|(previous, previous_id, _, _)| (start, id) > (previous, previous_id))
        {
            selected = Some((start, id, basic, entry));
        }
    }
    selected
        .map(|(_, id, basic, entry)| {
            let detail = entry.table("Value").ok_or_else(|| invalid_content(id))?;
            read_activity(package, id, basic, detail).ok_or_else(|| invalid_content(id))
        })
        .transpose()
}

fn basic_info<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let basic = package.record(ACTIVITY_TABLE, "BasicInfo", id)?;
    let name = package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)?;
    (name == ACTIVITY_TYPE && basic.str("Id") == Some(id)).then_some(basic)
}

fn details(package: &Package) -> Option<List<'_>> {
    package
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?
        .table("Activity")?
        .list("TypeAct46SideData")
}

fn activity_times(basic: Record<'_>) -> Option<(i64, i64, i64)> {
    let start = basic.i64("StartTime")?;
    let end = basic.i64("EndTime")?;
    let reward_end = basic.i64("RewardEndTime")?;
    (start > 0 && start <= end && end <= reward_end).then_some((start, end, reward_end))
}

fn read_activity(
    package: &Package,
    id: &str,
    basic: Record<'_>,
    detail: Record<'_>,
) -> Option<Activity> {
    let (start_ts, end_ts, reward_end_ts) = activity_times(basic)?;
    let constants = detail.table("ConstData")?;
    let stage_entries = detail.list("MonopolyStageDataMap")?;
    let mut stages = Vec::with_capacity(stage_entries.len());
    for index in 0..stage_entries.len() {
        let entry = stage_entries.table(index)?;
        let stage = read_stage(package, entry.table("Value")?)?;
        if entry.str("Key") != Some(stage.id.as_str()) {
            return None;
        }
        stages.push(stage);
    }
    stages.sort_by(|a, b| (a.sort_id, &a.id).cmp(&(b.sort_id, &b.id)));

    let training_stage_id = constants.str("TrainingStageId")?.to_owned();
    let entry_requirement = constants.str("EntryRequirement")?.to_owned();
    let combo_task_progress_count = constants.i64("ComboTaskProgressCount")?;
    if entry_requirement.is_empty()
        || stages
            .first()
            .is_none_or(|stage| stage.id != training_stage_id)
        || combo_task_progress_count <= 0
    {
        return None;
    }
    Some(Activity {
        id: id.to_owned(),
        start_ts,
        end_ts,
        reward_end_ts,
        entry_requirement,
        combo_task_progress_count,
        stages,
    })
}

fn read_stage(package: &Package, stage: Record<'_>) -> Option<Stage> {
    let node_icon_style_indices = integers(stage.list("NodeIconStyleIndexList")?)?;
    let resource_ids = strings(stage.list("ValidResourceIdList")?)?;
    let max_turn = stage.i64("MaxTurn")?;
    let task_required_amount = stage.i64("TaskRequiredAmount")?;
    if node_icon_style_indices.is_empty()
        || resource_ids.is_empty()
        || max_turn <= 0
        || task_required_amount <= 0
    {
        return None;
    }
    Some(Stage {
        id: stage.str("StageId")?.to_owned(),
        sort_id: stage.i64("SortId").unwrap_or_default(),
        start_ts: stage.i64("StartTs")?,
        max_turn,
        task_required_amount,
        rewards: stage
            .list("RewardList")
            .map(|list| RewardBundle::from_list(package, list))
            .unwrap_or_default(),
        buff_ids: stage
            .list("BuffIdList")
            .map_or_else(|| Some(Vec::new()), strings)?,
        node_icon_style_indices,
        resource_ids,
    })
}

fn integers(list: List<'_>) -> Option<Vec<i64>> {
    (0..list.len()).map(|index| list.i64(index)).collect()
}

fn strings(list: List<'_>) -> Option<Vec<String>> {
    (0..list.len())
        .map(|index| {
            list.str(index)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
        .collect()
}

fn invalid_content(id: &str) -> RuleError {
    RuleError::internal(format!("invalid Act46Side content for {id}"))
}
