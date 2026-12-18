use dtnext_data::Package;
use dtnext_rules_core::mission::{
    activity_missions, param_at, saved_value, stage_state, state_of, write_node, MissionDef,
    ACTIVITY_MISSION_TYPE, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
};
use dtnext_state::PlayerState;
use serde_json::json;

use super::{missions_open, ID};
use crate::ext::{ext_get, ext_set};
use crate::RuleError;

const TRIAL_RECORD: &[&str] = &["interlock", "missionProgress"];

pub(crate) fn refresh_mission_nodes(
    state: &mut PlayerState,
    missions: &[MissionDef],
) -> Result<(), RuleError> {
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
        let saved = saved_value(state, meta);
        write_node(state, meta, MISSION_STATE_ACTIVE, 1, value.max(saved))?;
    }
    Ok(())
}

pub(super) fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if missions_open(state, package, now) {
        let (_, missions) =
            activity_missions(package, ID).ok_or_else(|| RuleError::internal("联锁竞赛缺少任务配置"))?;
        refresh_mission_nodes(state, &missions)?;
    }
    Ok(())
}

pub(super) fn record_trial(
    state: &mut PlayerState,
    package: &Package,
    final_stage: &str,
    lock_keys: &[String],
    outposts: &[(&str, &str)],
) -> Result<(), RuleError> {
    let (_, missions) =
        activity_missions(package, ID).ok_or_else(|| RuleError::internal("联锁竞赛缺少任务配置"))?;
    for meta in missions {
        if meta.template != "CompleteInterlockStage" || param_at(&meta, 1) != final_stage {
            continue;
        }
        let required = param_at(&meta, 2);
        if !required.is_empty()
            && required.split('^').all(|stage| {
                outposts
                    .iter()
                    .any(|(outpost, key)| *outpost == stage && lock_keys.iter().any(|active| active == key))
            })
        {
            let mut path = TRIAL_RECORD.to_vec();
            path.push(&meta.id);
            ext_set(state, &path, json!(true))?;
        }
    }
    Ok(())
}
