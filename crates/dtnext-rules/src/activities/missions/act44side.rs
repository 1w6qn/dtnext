use dtnext_rules_core::prelude::*;
use super::*;
use crate::act44side::{MAIN_ENTRY, ORIGINAL, RERUN};

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

pub(crate) fn entry_unlocked(state: &mut PlayerState) -> bool {
    stage_cleared(state, MAIN_ENTRY)
}

pub fn refresh_informant(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    let Some(edition) = crate::act44side::edition_at(pkg, now, true) else {
        return Ok(());
    };
    if !entry_unlocked(state) {
        return Ok(());
    }
    if let Some((_, missions)) = activity_missions(pkg, edition) {
        for meta in missions {
            stage_clear::refresh_mission(state, pkg, &meta)?;
        }
    }
    Ok(())
}

pub(crate) fn record_informant_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage_id: &str,
    rank: i64,
) -> RuleResult {
    if rank < 2 || !crate::act44side::stage_belongs(stage_id) || !entry_unlocked(state) {
        return Ok(());
    }
    let Some(edition) = crate::act44side::edition_at(pkg, started_at, false) else {
        return Ok(());
    };
    let Some((_, missions)) = activity_missions(pkg, edition) else {
        return Ok(());
    };
    for meta in missions {
        if !param_at(&meta, 1).split('^').any(|id| id == stage_id)
            || !mission_active(state, pkg, &meta)
        {
            continue;
        }
        let value = saved_value(state, &meta).max(0);
        let value = match (meta.template.as_str(), param_at(&meta, 0)) {
            ("CompleteAnyStage", "0") if rank >= int_or(param_at(&meta, 2), 2) => value.max(1),
            ("CompleteStageAct", "0") => value.saturating_add(1),
            ("CompleteStageAct", "1") if rank >= int_or(param_at(&meta, 3), 2) => {
                value.saturating_add(1)
            }
            _ => continue,
        };
        write_node(state, &meta, MISSION_STATE_ACTIVE, target_of(&meta), value)?;
    }
    Ok(())
}

pub(crate) fn claim_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> bool {
    entry_unlocked(state) && crate::act44side::edition_at(pkg, now, true) == Some(activity_id)
}
