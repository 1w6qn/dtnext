use dtnext_rules_core::prelude::*;
use crate::activities::missions::*;
use crate::act45side::{active, entered, stage_belongs, ID};

pub fn refresh_act45side_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if !claim_open(state, pkg, now) {
        return Ok(());
    }
    for meta in &unlocked_missions(state, pkg, ID) {
        update(state, pkg, meta)?;
    }
    Ok(())
}

pub(crate) fn record_act45side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
    runs: i64,
) -> RuleResult {
    if rank_passed(rank) && stage_belongs(stage) && active(pkg, started_at, false) && entered(state) {
        for meta in &unlocked_missions(state, pkg, ID) {
            stage::records::update_cumulative(state, pkg, meta, Some((stage, runs)))?;
        }
    }
    Ok(())
}

pub(crate) fn update(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> RuleResult<bool> {
    stage::records::update_cumulative(state, pkg, meta, None)
}

pub(crate) fn claim_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> bool {
    active(pkg, now, true) && entered(state)
}
