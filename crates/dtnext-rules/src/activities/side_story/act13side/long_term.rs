use dtnext_rules_core::prelude::*;
use super::{
    content::{Activity, LongMission, LongRequirement},
    give_rewards, EXT, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED, RERUN,
};
use dtnext_rules_core::mission::{
    ACTIVITY_MISSION_TYPE, MissionProgress, saved_value_at, state_of, write_mission_node,
};

fn daily_commits(state: &mut PlayerState, activity: &Activity) -> i64 {
    state
        .get_i64(&["dnExt", EXT, &activity.id, "dailyCommits"])
        .unwrap_or_else(|| {
            activity
                .long_missions
                .iter()
                .filter_map(|(id, mission)| {
                    matches!(mission.requirement, LongRequirement::Daily { .. })
                        .then(|| saved_value_at(state, ACTIVITY_MISSION_TYPE, id))
                })
                .max()
                .unwrap_or(0)
        })
}

pub(super) fn record_daily_commit(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
) -> RuleResult {
    let count = daily_commits(state, activity).saturating_add(1);
    state.set_i64(&["dnExt", EXT, &activity.id, "dailyCommits"], count)?;
    refresh(state, activity, now, None)
}

pub(super) fn refresh(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
    win: Option<(&str, i64)>,
) -> RuleResult {
    let daily = daily_commits(state, activity);
    for (id, mission) in &activity.long_missions {
        if !activity
            .orgs
            .get(&mission.org_id)
            .is_some_and(|org| now >= org.open_time)
        {
            continue;
        }
        if state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED {
            continue;
        }
        let saved = saved_value_at(state, ACTIVITY_MISSION_TYPE, id);
        let target = target(&mission.requirement);
        let value = match &mission.requirement {
            LongRequirement::Stage { stage_id, stars, .. } => {
                let advance = win.is_some_and(|(stage, grade)| stage == stage_id && grade >= *stars);
                saved.saturating_add(i64::from(advance))
            }
            LongRequirement::Stages { stages, .. } => {
                let advance = win.is_some_and(|(stage, _)| stages.iter().any(|id| id == stage));
                saved.saturating_add(i64::from(advance))
            }
            LongRequirement::Daily { .. } => saved.max(daily),
        };
        write_act13side_mission(state, id, MISSION_STATE_ACTIVE, MissionProgress { target, value })?;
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
    state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_ACTIVE
        && saved_value_at(state, ACTIVITY_MISSION_TYPE, id) >= target(&mission.requirement)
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
) -> RuleResult<super::LongReward> {
    let mission = activity
        .long_missions
        .get(id).or_bad_request("未知的长期事务")?;
    RuleError::reject_if(!claimable(state, activity, now, id, mission), "长期事务尚未完成或已提交")?;
    let (items, change) = claim(state, package, activity, now, id, mission)?;
    after_claim(state, activity, now)?;
    Ok(super::LongReward {
        items,
        prestige: json!({"orgId": mission.org_id, "change": change}),
    })
}

pub(super) fn commit_group(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
    group_id: &str,
) -> RuleResult<super::GroupReward> {
    let ids = activity
        .long_groups
        .get(group_id).or_bad_request("未知的长期事务组")?;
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
    let change = group_change.or_bad_request("该组没有可提交的长期事务")?;
    after_claim(state, activity, now)?;
    Ok(super::GroupReward {
        items,
        prestige: json!({"orgId": org_id, "change": change}),
        each,
    })
}

fn claim(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
    id: &str,
    mission: &LongMission,
) -> RuleResult<(Vec<Value>, [i64; 2])> {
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
    write_act13side_mission(state, id, MISSION_STATE_CLAIMED, MissionProgress { target, value: target })?;
    state.record_rule("提交已完成的长期事务并领取奖励");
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
    if state_of(state, ACTIVITY_MISSION_TYPE, &original_id) != MISSION_STATE_CLAIMED {
        return None;
    }
    let entries = package
        .record("replicate_table", "Replications", RERUN)?
        .list("ReplicateList")?;
    entries.records()
        .find_map(|row| {
            let item = row.table("Item")?;
            if item.str("Id") != Some(item_id) {
                return None;
            }
            let reward = RewardBundle::from_record(package, row.table("ReplicateTokenItem")?).ok()?;
            (reward.id == "REP_COIN" && reward.count > 0).then_some(reward)
        })
}

fn after_claim(state: &mut PlayerState, activity: &Activity, now: i64) -> RuleResult {
    refresh(state, activity, now, None)?;
    if activity
        .long_missions
        .keys()
        .all(|id| state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED)
    {
        state.set_i64(&["mission", "missionGroups", &activity.id], 1)?;
    }
    Ok(())
}

fn write_act13side_mission(
    state: &mut PlayerState,
    id: &str,
    status: i64,
    progress: MissionProgress,
) -> RuleResult<bool> {
    write_mission_node(
        state, ACTIVITY_MISSION_TYPE, id, status,
        progress.target, progress.value.clamp(0, progress.target),
    )
}
