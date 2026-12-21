use dtnext_rules_core::prelude::*;
use super::*;
use crate::act42side::content;

fn unlocked(state: &mut PlayerState) -> bool {
    stage_cleared(state, "main_01-10")
}

pub(crate) fn claim_open(state: &mut PlayerState, pkg: &Package, now: i64, edition: &str) -> bool {
    content::edition_at(pkg, now, true) == Some(edition) && unlocked(state)
}

pub(crate) fn refresh_gunsmith_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> RuleResult {
    let edition = some_or!(content::edition_at(pkg, now, true), return Ok(()));
    if !unlocked(state) {
        return Ok(());
    }
    stage_clear::ClearRule::Ranked.apply(state, pkg, edition, None)
}

pub(crate) fn record_gunsmith_battle(
    state: &mut PlayerState,
    pkg: &Package,
    edition: &str,
    stage: &str,
    rank: i64,
) -> RuleResult {
    if !crate::act42side::stage_belongs(stage) || !matches!(rank, 2 | 3) || !unlocked(state) {
        return Ok(());
    }
    stage_clear::ClearRule::Ranked.apply(state, pkg, edition, Some((stage, rank)))
}
