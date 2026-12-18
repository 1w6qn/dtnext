use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{
    content::{Activity, LongMission, LongRequirement},
    give_rewards, EXT, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED, RERUN,
};
use dtnext_rules_core::mission::{ACTIVITY_MISSION_TYPE, state_of, progress_entries, write_mission_node};
use crate::RuleError;

fn daily_commits(state: &mut PlayerState, activity: &Activity) -> i64 {
    state
        .get_i64(&["dnExt", EXT, &activity.id, "dailyCommits"])
        .unwrap_or_else(|| {
            // 导入档的累计任务保留已记录的完成次数。
            activity
                .long_missions
                .iter()
                .filter_map(|(id, mission)| {
                    matches!(mission.requirement, LongRequirement::Daily { .. })
                        .then(|| act13side_mission_progress(state, id).1)
                })
                .max()
                .unwrap_or(0)
        })
}

pub(super) fn record_daily_commit(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
) -> Result<(), RuleError> {
    let count = daily_commits(state, activity).saturating_add(1);
    state.set_i64(&["dnExt", EXT, &activity.id, "dailyCommits"], count)?;
    refresh(state, activity, now, None)
}

pub(super) fn refresh(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
    win: Option<(&str, i64)>,
) -> Result<(), RuleError> {
    let daily = daily_commits(state, activity);
    for (id, mission) in &activity.long_missions {
        if !activity
            .orgs
            .get(&mission.org_id)
            .is_some_and(|org| now >= org.open_time)
        {
            continue;
        }
        let (status, saved) = act13side_mission_progress(state, id);
        if status == MISSION_STATE_CLAIMED {
            continue;
        }
        let (target, next) = match &mission.requirement {
            LongRequirement::Stage {
                stage_id,
                stars,
                target,
            } => {
                let advance =
                    win.is_some_and(|(stage, grade)| stage == stage_id && grade >= *stars);
                (*target, saved.saturating_add(i64::from(advance)))
            }
            LongRequirement::Stages { stages, target } => {
                let advance = win.is_some_and(|(stage, _)| stages.iter().any(|id| id == stage));
                (*target, saved.saturating_add(i64::from(advance)))
            }
            LongRequirement::Daily { target } => (*target, saved.max(daily)),
        };
        write_act13side_mission(state, id, MISSION_STATE_ACTIVE, target, next)?;
    }
    Ok(())
}

fn target(requirement: &LongRequirement) -> i64 {
    match requirement {
        LongRequirement::Stage { target, .. }
        | LongRequirement::Stages { target, .. }
        | LongRequirement::Daily { target } => *target,
    }
}

fn claimable(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
    id: &str,
    mission: &LongMission,
) -> bool {
    let (status, value) = act13side_mission_progress(state, id);
    status == MISSION_STATE_ACTIVE
        && value >= target(&mission.requirement)
        && activity
            .orgs
            .get(&mission.org_id)
            .is_some_and(|org| now >= org.open_time)
}

pub(super) fn commit(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
    id: &str,
) -> Result<Value, RuleError> {
    let mission = activity
        .long_missions
        .get(id)
        .ok_or_else(|| RuleError::bad_request("未知的长期事务"))?;
    if !claimable(state, activity, now, id, mission) {
        return Err(RuleError::bad_request("长期事务尚未完成或已提交"));
    }
    let (items, change) = claim(state, package, activity, now, id, mission)?;
    after_claim(state, activity, now)?;
    Ok(json!({"items": items, "prestige": {"orgId": mission.org_id, "change": change}}))
}

pub(super) fn commit_group(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
    group_id: &str,
) -> Result<Value, RuleError> {
    let ids = activity
        .long_groups
        .get(group_id)
        .ok_or_else(|| RuleError::bad_request("未知的长期事务组"))?;
    let mut items = Vec::new();
    let mut each = Vec::new();
    let mut group_change: Option<[i64; 2]> = None;
    let mut org_id = "";
    for id in ids {
        let mission = &activity.long_missions[id];
        if !claimable(state, activity, now, id, mission) {
            continue;
        }
        let (received, change) = claim(state, package, activity, now, id, mission)?;
        items.extend(received);
        org_id = &mission.org_id;
        each.push(json!({"missionId": id, "prestige": {"orgId": org_id, "change": change}}));
        group_change = Some([
            group_change.map_or(change[0], |previous| previous[0]),
            change[1],
        ]);
    }
    let change = group_change.ok_or_else(|| RuleError::bad_request("该组没有可提交的长期事务"))?;
    after_claim(state, activity, now)?;
    Ok(json!({"items": items, "prestige": {"orgId": org_id, "change": change}, "each": each}))
}

fn claim(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
    id: &str,
    mission: &LongMission,
) -> Result<(Vec<Value>, [i64; 2]), RuleError> {
    let rewards = mission
        .rewards
        .iter()
        .map(|reward| {
            rerun_reward(state, package, &activity.id, id, &reward.id)
                .unwrap_or_else(|| reward.clone())
        })
        .collect::<Vec<_>>();
    let result = give_rewards(state, package, now, activity, &mission.org_id, &rewards)?;
    let target = target(&mission.requirement);
    write_act13side_mission(state, id, MISSION_STATE_CLAIMED, target, target)?;
    Ok(result)
}

fn rerun_reward(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
    mission_id: &str,
    item_id: &str,
) -> Option<RewardBundle> {
    if activity_id != RERUN {
        return None;
    }
    let suffix = mission_id.strip_prefix("13sreActivity_")?;
    let original_id = format!("13sideActivity_{suffix}");
    if act13side_mission_progress(state, &original_id).0 != MISSION_STATE_CLAIMED {
        return None;
    }
    let entries = package
        .record("replicate_table", "Replications", RERUN)?
        .list("ReplicateList")?;
    (0..entries.len())
        .filter_map(|index| entries.table(index))
        .find_map(|row| {
            let item = row.table("Item")?;
            if item.str("Id") != Some(item_id) {
                return None;
            }
            let reward = RewardBundle::from_record(package, row.table("ReplicateTokenItem")?);
            (reward.id == "REP_COIN" && reward.count > 0).then_some(reward)
        })
}

fn after_claim(state: &mut PlayerState, activity: &Activity, now: i64) -> Result<(), RuleError> {
    refresh(state, activity, now, None)?;
    if activity
        .long_missions
        .keys()
        .all(|id| act13side_mission_progress(state, id).0 == MISSION_STATE_CLAIMED)
    {
        state.set_i64(&["mission", "missionGroups", &activity.id], 1)?;
    }
    Ok(())
}

fn act13side_mission_progress(state: &mut PlayerState, id: &str) -> (i64, i64) {
    let status = state_of(state, ACTIVITY_MISSION_TYPE, id);
    let value = progress_entries(state, ACTIVITY_MISSION_TYPE, id)
        .next()
        .map_or(0, |(_, value)| value);
    (status, value)
}

fn write_act13side_mission(
    state: &mut PlayerState,
    id: &str,
    status: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    write_mission_node(state, ACTIVITY_MISSION_TYPE, id, status, target, value.clamp(0, target))
}
