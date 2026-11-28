use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use crate::RuleError;

use super::{
    ensure_medal_entry, entry_done, mark_pending_finished, medal_defs, param_num, saved_progress,
    settle_collection_defs,
};

pub(crate) fn record_autochess_season_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
    cleared_mode: &str,
    bands: usize,
    bonds: usize,
    band_badges: usize,
) -> Result<(), RuleError> {
    let defs = medal_defs(package, now);
    let mut finished = Vec::new();
    for def in defs
        .iter()
        .filter(|def| def.params.first().is_some_and(|id| id == activity))
    {
        let id = def.id.as_str();
        if entry_done(state, id) {
            continue;
        }
        let previous = saved_progress(state, id);
        let current = match def.template.as_str() {
            "ActivityAutoChessPassGame"
                if def
                    .params
                    .get(2)
                    .is_some_and(|modes| modes.split(';').any(|mode| mode == cleared_mode)) =>
            {
                previous.saturating_add(1)
            }
            "ActivityAutoChessBandBadgeCount" => band_badges as i64,
            "ActivityAutoChessPassWithBandAccumulative" => bands as i64,
            "ActivityAutoChessPassWithBondAccumulative" => bonds as i64,
            _ => continue,
        };
        let target = param_num(&def.params, 1, 0);
        if target <= 0 || current <= previous {
            continue;
        }
        let current = current.min(target);
        ensure_medal_entry(state, id)?;
        state.set_value(&["medal", "medals", id, "val"], json!([[current, target]]))?;
        if current >= target {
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
    Ok(())
}
