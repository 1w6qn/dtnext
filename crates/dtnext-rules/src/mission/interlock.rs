use super::*;
use crate::ext::{ext_get, ext_set};
use crate::interlock::{missions_open, ID};

const TRIAL_RECORD: &[&str] = &["interlock", "missionProgress"];

fn refresh_nodes(state: &mut PlayerState, missions: &[MissionDef]) -> Result<(), RuleError> {
    let group_path = ["mission", "missionGroups", ID];
    if !state.contains(&group_path) {
        state.set_i64(&group_path, 0)?;
    }
    for meta in missions {
        if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == MISSION_STATE_CLAIMED {
            continue;
        }
        let value = match meta.template.as_str() {
            "CompleteAnyStage" => {
                let rank = param_at(meta, 2).parse().unwrap_or(3);
                i64::from(stage_state(state, param_at(meta, 1)) >= rank)
            }
            "CompleteInterlockStage" => {
                let mut path = TRIAL_RECORD.to_vec();
                path.push(&meta.id);
                i64::from(ext_get(state, &path).and_then(|value| value.as_bool()) == Some(true))
            }
            _ => continue,
        };
        let saved = progress_of(state, meta)
            .first()
            .map_or(0, |(_, value)| *value);
        write_node(state, meta, MISSION_STATE_ACTIVE, 1, value.max(saved))?;
    }
    Ok(())
}

pub(crate) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if missions_open(state, package, now) {
        let (_, missions) = activity_missions(package, ID)
            .ok_or_else(|| RuleError::internal("联锁竞赛缺少任务配置"))?;
        refresh_nodes(state, &missions)?;
    }
    Ok(())
}

pub(crate) fn record_trial(
    state: &mut PlayerState,
    package: &Package,
    final_stage: &str,
    lock_keys: &[String],
    outposts: &[(&str, &str)],
) -> Result<(), RuleError> {
    let (_, missions) = activity_missions(package, ID)
        .ok_or_else(|| RuleError::internal("联锁竞赛缺少任务配置"))?;
    for meta in missions {
        if meta.template != "CompleteInterlockStage" || param_at(&meta, 1) != final_stage {
            continue;
        }
        let required = param_at(&meta, 2);
        if !required.is_empty()
            && required.split('^').all(|stage| {
                outposts.iter().any(|(outpost, key)| {
                    *outpost == stage && lock_keys.iter().any(|active| active == key)
                })
            })
        {
            let mut path = TRIAL_RECORD.to_vec();
            path.push(&meta.id);
            ext_set(state, &path, json!(true))?;
        }
    }
    Ok(())
}

pub(super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !missions_open(state, package, now) || matches!(request, ActivityClaim::Group(_)) {
        return Ok(out);
    }
    let (group, missions) = activity_missions(package, ID)
        .ok_or_else(|| RuleError::internal("联锁竞赛缺少任务配置"))?;
    refresh_nodes(state, &missions)?;
    let mut one = [String::new()];
    for id in activity_claim_ids(ID, request, &group, &mut one) {
        let Some(meta) = missions.iter().find(|mission| mission.id == *id) else {
            continue;
        };
        if state_of(state, ACTIVITY_MISSION_TYPE, id) != MISSION_STATE_ACTIVE
            || !progress_full(state, meta)
            || !conditions_met(state, package, meta)
        {
            continue;
        }
        grant_mission_rewards(
            state,
            package,
            now,
            &meta.rewards,
            &mut out,
            ACTIVITY_MISSION_TYPE,
            true,
        )?;
        write_node(state, meta, MISSION_STATE_CLAIMED, 1, 1)?;
        out.changed = true;
    }
    complete_rewardless_activity_group(state, ID, &group)?;
    Ok(out)
}
