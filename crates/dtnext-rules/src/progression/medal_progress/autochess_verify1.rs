use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use crate::RuleError;

use super::{
    ACTIVITY_BASIC_INFO, ACTIVITY_TABLE, ensure_medal_entry, entry_done, in_activity_window,
    mark_pending_finished, medal_defs, param_num, saved_progress, saved_target,
    settle_collection_defs,
};

const ACTIVITY: &str = "act1vautochess";

pub(crate) fn record_autochess_verify1_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    promotions: i64,
    cleared_mode: Option<&str>,
) -> Result<Vec<String>, RuleError> {
    if promotions <= 0 && cleared_mode.is_none() {
        return Ok(Vec::new());
    }
    let Some(activity) = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ACTIVITY) else {
        return Ok(Vec::new());
    };
    let window = (
        activity.i64("StartTime").unwrap_or(0),
        activity.i64("EndTime").unwrap_or(0),
    );
    if !in_activity_window(window, now) {
        return Ok(Vec::new());
    }

    let defs = medal_defs(pkg, now);
    let mut finished = Vec::new();
    for def in defs
        .iter()
        .filter(|def| def.params.first().is_some_and(|id| id == ACTIVITY))
    {
        let delta = match def.template.as_str() {
            "ActivityAutoChessCharChessUpgrade" => promotions,
            "ActivityAutoChessPassGame" => i64::from(
                cleared_mode.is_some_and(|mode| def.params.get(2).is_some_and(|id| id == mode)),
            ),
            _ => continue,
        };
        let id = def.id.as_str();
        if delta <= 0 || entry_done(state, id) {
            continue;
        }
        let target = saved_target(state, id).unwrap_or_else(|| param_num(&def.params, 1, 0));
        if target <= 0 {
            continue;
        }
        let progress = saved_progress(state, id).saturating_add(delta).min(target);
        ensure_medal_entry(state, id)?;
        state.set_value(&["medal", "medals", id, "val"], json!([[progress, target]]))?;
        if progress >= target {
            state.set_i64(&["medal", "medals", id, "fts"], now)?;
            finished.push(def.id.clone());
        }
    }
    if !finished.is_empty() {
        let collections =
            settle_collection_defs(state, &defs, now, finished.iter().cloned().collect())?;
        finished.extend(collections);
        mark_pending_finished(state, &finished);
    }
    Ok(finished)
}
