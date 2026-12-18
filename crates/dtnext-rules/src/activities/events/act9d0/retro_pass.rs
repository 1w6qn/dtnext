//! 记录回溯首通来源，在复刻领奖期补入可领取的回溯区块。

use dtnext_data::Package;
use dtnext_rules_core::activity::tables::dictionary;
use dtnext_rules_core::tables::{
    ACTIVITY_BASIC_INFO, ACTIVITY_TABLE, RETRO_ACT_LIST, RETRO_ROOT_CLASS, RETRO_TABLE,
};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

pub(crate) const HISTORY: &str = "act9d0Retro";

fn future_rerun(package: &Package, retro_id: &str, now: i64) -> bool {
    package
        .record(RETRO_TABLE, RETRO_ACT_LIST, retro_id)
        .and_then(|row| row.list("LinkedActId"))
        .is_some_and(|ids| {
            (0..ids.len()).filter_map(|i| ids.str(i)).any(|id| {
                super::is_activity(package, id)
                    && package
                        .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)
                        .is_some_and(|row| {
                            row.bool("IsReplicate") == Some(true)
                                && row.i64("StartTime").is_some_and(|start| start > now)
                        })
            })
        })
}

pub(crate) fn record_clear(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    started_at: i64,
) -> Result<(), RuleError> {
    if let Some(retro_id) = super::retro_id(package, stage, started_at)
        .filter(|id| future_rerun(package, id, started_at))
    {
        state.set_i64(&["dnExt", HISTORY, "stages", retro_id, stage], started_at)?;
    }
    Ok(())
}

pub(super) fn refresh_permissions(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(root) = package.root_record(RETRO_TABLE, RETRO_ROOT_CLASS) else {
        return Ok(());
    };
    let tracked = state.get(&["dnExt", HISTORY, "stages"]);
    let Some(tracked) = tracked.as_ref().and_then(Value::as_object) else {
        return Ok(());
    };
    let mut additions = Vec::new();
    for (retro_id, retro) in dictionary(root, RETRO_ACT_LIST) {
        if !tracked.contains_key(retro_id) {
            continue;
        }
        let Some(ids) = retro.list("LinkedActId") else {
            continue;
        };
        for id in (0..ids.len()).filter_map(|i| ids.str(i)) {
            if !super::is_activity(package, id)
                || !super::rewarding(package, id, now)
                || !package
                    .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)
                    .is_some_and(|row| row.bool("IsReplicate") == Some(true))
                || state.get_i64(&["dnExt", HISTORY, "claimed", id]).is_some()
            {
                continue;
            }
            if tracked[retro_id].as_object().is_some_and(|stages| {
                stages
                    .keys()
                    .any(|stage| super::first_coin_count(id, stage).is_some())
            }) {
                additions.push(retro_id);
            }
        }
    }
    if additions.is_empty() {
        return Ok(());
    }
    let mut permissions = match state.get(&["retro", "rewardPerm"]) {
        Some(Value::Array(ids)) if ids.iter().all(Value::is_string) => ids,
        None => Vec::new(),
        _ => return Err(RuleError::internal("retro.rewardPerm 必须是回溯 ID 列表")),
    };
    for id in additions {
        if !permissions.iter().any(|value| value.as_str() == Some(id)) {
            permissions.push(json!(id));
        }
    }
    state.set_value(&["retro", "rewardPerm"], Value::Array(permissions))?;
    Ok(())
}
