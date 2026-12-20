use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use super::{
    ensure_medal_entry, entry_done, activity_medals, mark_pending_finished, medal_defs,
    saved_progress, settle_collection_defs,
};
use crate::RuleError;

/// 更新勋章前，战斗结算已写回区域和创伤干预状态。
pub(crate) fn settle_act42d0_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    battle: activity_medals::Act42D0Battle<'_>,
) -> Result<Vec<String>, RuleError> {
    if !dtnext_rules_core::activity::window::event_open(package, battle.activity_id, now) {
        return Ok(Vec::new());
    }

    let defs = medal_defs(package, now);
    let mut finished = Vec::new();
    for def in defs.iter().filter(|def| battle.includes(def)) {
        let id = def.id.as_str();
        if entry_done(state, id) {
            continue;
        }
        let previous = saved_progress(state, id);
        let Some((progress, target)) = battle.progress(state, def, previous) else {
            continue;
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
    mark_pending_finished(state, &finished)?;
    Ok(finished)
}
