use dtnext_rules_core::prelude::*;
use crate::activities::missions::*;
use crate::act25side::content::{self, ORIGINAL, RERUN};

pub fn refresh_lone_trail(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    let edition = some_or!(content::edition_at(pkg, now, true), return Ok(()));
    if !content::main_entry_cleared(state) {
        return Ok(());
    }
    stage::clear::ClearRule::LoneTrail.apply(state, pkg, edition, None)
}

pub(crate) fn record_lone_trail_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
    runs: i64,
) -> RuleResult {
    if !content::stage_belongs(stage) || !rank_passed(rank) {
        return Ok(());
    }
    let edition = some_or!(content::edition_at(pkg, started_at, false), return Ok(()));
    stage::clear::ClearRule::LoneTrail.apply(state, pkg, edition, Some((stage, rank, runs)))
}

pub(crate) fn claim_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> bool {
    content::edition_at(pkg, now, true) == Some(activity_id) && content::main_entry_cleared(state)
}

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}
