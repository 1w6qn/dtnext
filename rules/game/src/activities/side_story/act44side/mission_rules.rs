use dtnext_rules_core::prelude::*;
use crate::activities::missions::*;
use crate::act44side::{ORIGINAL, RERUN};
pub(crate) use super::entry_unlocked;

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

pub fn refresh_informant(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    let edition = some_or!(crate::act44side::edition_at(pkg, now, true), return Ok(()));
    if !entry_unlocked(state) {
        return Ok(());
    }
    stage::clear::ClearRule::Informant.apply(state, pkg, edition, None)
}

pub(crate) fn record_informant_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage_id: &str,
    rank: i64,
    runs: i64,
) -> RuleResult {
    if !rank_passed(rank) || !crate::act44side::stage_belongs(stage_id) || !entry_unlocked(state) {
        return Ok(());
    }
    let edition = some_or!(crate::act44side::edition_at(pkg, started_at, false), return Ok(()));
    stage::clear::ClearRule::Informant.apply(state, pkg, edition, Some((stage_id, rank, runs)))
}

pub(crate) fn claim_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> bool {
    entry_unlocked(state) && crate::act44side::edition_at(pkg, now, true) == Some(activity_id)
}
