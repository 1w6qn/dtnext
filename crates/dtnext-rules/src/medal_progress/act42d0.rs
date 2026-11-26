use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use super::{
    ensure_medal_entry, entry_done, in_activity_window, mark_pending_finished, medal_defs,
    param_num, refresh_ungrouped_activity_medals, saved_progress, settle_collection_defs,
    ACTIVITY_BASIC_INFO, ACTIVITY_TABLE,
};
use crate::RuleError;

pub(crate) fn settle_act42d0_claim_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<Vec<String>, RuleError> {
    refresh_ungrouped_activity_medals(state, package, now, activity_id)
}

/// 战斗结算已写回区域和创伤干预状态。重放同一结算时按同样的顺序更新勋章。
pub(crate) fn settle_act42d0_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    completed_challenges: i64,
    assist_pass: bool,
) -> Result<Vec<String>, RuleError> {
    let Some(activity) = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id) else {
        return Ok(Vec::new());
    };
    let window = (
        activity.i64("StartTime").unwrap_or(0),
        activity.i64("EndTime").unwrap_or(0),
    );
    if !in_activity_window(window, now) {
        return Ok(Vec::new());
    }

    let defs = medal_defs(package, now);
    let mut finished = Vec::new();
    for def in defs.iter().filter(|def| {
        matches!(
            def.template.as_str(),
            "Act42D0UnlockArea" | "Act42D0UseAssistPassStage" | "Act42D0FinishChallenge"
        ) && def.params.first().is_some_and(|id| id == activity_id)
    }) {
        let id = def.id.as_str();
        if entry_done(state, id) {
            continue;
        }
        let previous = saved_progress(state, id);
        let (progress, target) = match def.template.as_str() {
            "Act42D0UnlockArea" => {
                let Some(area_id) = def.params.get(1) else {
                    continue;
                };
                let unlocked = state
                    .get(&["activity", "TYPE_ACT42D0", activity_id, "areas", area_id])
                    .is_some_and(|area| area.is_object());
                (i64::from(unlocked), 1)
            }
            "Act42D0UseAssistPassStage" => (
                previous.saturating_add(i64::from(assist_pass)),
                param_num(&def.params, 1, 0),
            ),
            "Act42D0FinishChallenge" => (completed_challenges, param_num(&def.params, 1, 0)),
            _ => continue,
        };
        let progress = progress.min(target);
        if target <= 0 || progress <= previous {
            continue;
        }
        ensure_medal_entry(state, id)?;
        state.set_value(&["medal", "medals", id, "val"], json!([[progress, target]]))?;
        if progress == target {
            state.set_i64(&["medal", "medals", id, "fts"], now)?;
            finished.push(def.id.clone());
        }
    }
    let collections =
        settle_collection_defs(state, &defs, now, finished.iter().cloned().collect())?;
    finished.extend(collections);
    mark_pending_finished(state, &finished);
    Ok(finished)
}
