use dtnext_rules_core::prelude::*;
use super::*;
use crate::act25side::content::{self, ENTRY_STAGE, ORIGINAL, RERUN};

pub fn refresh_lone_trail(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    let Some(edition) = content::edition_at(pkg, now, true) else {
        return Ok(());
    };
    if !content::stage_clear(state, ENTRY_STAGE) {
        return Ok(());
    }
    if let Some((_, missions)) = activity_missions(pkg, edition) {
        for meta in missions {
            if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == 0
                && conditions_met(state, pkg, &meta)
            {
                set_node(state, &meta, MISSION_STATE_ACTIVE, target_of(&meta), 0)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn record_lone_trail_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> RuleResult {
    if !content::stage_belongs(stage) || rank < 2 {
        return Ok(());
    }
    let Some(edition) = content::edition_at(pkg, started_at, false) else {
        return Ok(());
    };
    stage_clear::record_clear(state, pkg, edition, stage, rank)
}

pub(crate) fn claim_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> bool {
    content::edition_at(pkg, now, true) == Some(activity_id) && content::stage_clear(state, ENTRY_STAGE)
}

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}
