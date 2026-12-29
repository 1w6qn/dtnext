use super::{active_schedule_id, DATA_MAP_FIELD, OPEN_SERVER_TABLE};
use crate::mission::progress::evaluate_value;
use dtnext_rules_core::mission::{
    meta_from_record, saved_value, set_node, state_of, target_of, MissionDef,
    MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
};
use dtnext_rules_core::prelude::*;

pub(crate) const BUCKET: &str = "OPENSERVER";

struct Missions<'a> {
    group: &'a str,
    tasks: Vec<MissionDef>,
}

impl<'a> Missions<'a> {
    fn load(state: &mut PlayerState, package: &'a Package, now: i64) -> RuleResult<Option<Self>> {
        // 旧版任务按注册时的排期分组，版本切换后不能再领一套相同奖励。
        let Some(registered) = state.get_i64(&["status", "registerTs"]).filter(|&ts| ts <= now) else {
            return Ok(None);
        };
        let Some(group) = active_schedule_id(package, registered)? else { return Ok(None) };
        if package.key_iter(OPEN_SERVER_TABLE, DATA_MAP_FIELD).into_iter().flatten()
            .any(|id| state.get_i64(&["mission", "missionGroups", id]) == Some(1))
        {
            return Ok(None);
        }
        let data = package.record(OPEN_SERVER_TABLE, DATA_MAP_FIELD, group)
            .or_internal("开服任务缺少排期配置")?;
        let members = data.table("OpenServerMissionGroup")
            .and_then(|row| row.list("MissionIds")).or_internal("缺少开服任务组")?;
        let mut tasks = Vec::new();
        for row in data.records("OpenServerMissionData") {
            let id = row.require_str("Id")?;
            let mut meta = meta_from_record(id, &row, None).or_internal("开服任务配置无效")?;
            RuleError::internal_if(meta.ty != BUCKET || meta.mission_group != group,
                "开服任务与排期不符")?;
            meta.rewards = RewardBundle::from_list(package, row.list("Rewards").or_internal("开服任务缺少奖励")?)?;
            tasks.push(meta);
        }
        RuleError::internal_if(tasks.is_empty() || members.len() != tasks.len()
            || (0..members.len()).any(|i| !tasks.iter().any(|task| Some(task.id.as_str()) == members.str(i))),
            "开服任务组成员与任务配置不符")?;
        Ok(Some(Self { group, tasks }))
    }

    fn sync_group(&self, state: &mut PlayerState) -> RuleResult {
        let complete = self.tasks.iter().all(|task| state_of(state, BUCKET, &task.id) == MISSION_STATE_CLAIMED);
        state.set_i64(&["mission", "missionGroups", self.group], i64::from(complete))?;
        Ok(())
    }
}

fn progress(state: &mut PlayerState, package: &Package, task: &MissionDef) -> RuleResult<i64> {
    let current = evaluate_value(state, package, task);
    RuleError::internal_if(current < 0, "无法计算开服任务进度")?;
    Ok(saved_value(state, task).max(current))
}

pub(super) fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let Some(missions) = Missions::load(state, package, now)? else { return Ok(()) };
    for task in &missions.tasks {
        if state_of(state, BUCKET, &task.id) != MISSION_STATE_CLAIMED {
            let value = progress(state, package, task)?;
            set_node(state, task, MISSION_STATE_ACTIVE, target_of(task), value)?;
        }
    }
    missions.sync_group(state)
}

pub(crate) fn claim(
    state: &mut PlayerState, package: &Package, now: i64, id: &str,
) -> RuleResult<Option<Vec<RewardBundle>>> {
    if active_schedule_id(package, now)?.is_none() || state_of(state, BUCKET, id) != MISSION_STATE_ACTIVE {
        return Ok(None);
    }
    let Some(missions) = Missions::load(state, package, now)? else { return Ok(None) };
    let Some(task) = missions.tasks.iter().find(|task| task.id == id) else { return Ok(None) };
    let target = target_of(task);
    if progress(state, package, task)? < target {
        return Ok(None);
    }
    set_node(state, task, MISSION_STATE_CLAIMED, target, target)?;
    missions.sync_group(state)?;
    state.record_rule("领取开服任务奖励");
    Ok(Some(task.rewards.clone()))
}
