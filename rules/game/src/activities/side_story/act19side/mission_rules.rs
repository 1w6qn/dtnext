use dtnext_rules_core::prelude::*;
use crate::activities::missions::*;
use crate::act19side::{edition_at, entered, ORIGINAL, RERUN};

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

pub(crate) fn refresh_act19side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> RuleResult {
    if let Some(edition) = edition_at(pkg, now, true) {
        update_missions(state, pkg, edition, None)?;
    }
    Ok(())
}

pub(crate) fn record_act19side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage_id: &str,
    rank: i64,
    runs: i64,
) -> RuleResult {
    if !matches!(rank, 2 | 3) {
        return Ok(());
    }
    if let Some(edition) = edition_at(pkg, started_at, false) {
        update_missions(state, pkg, edition, Some((stage_id, rank, runs)))?;
    }
    Ok(())
}

fn update_missions(
    state: &mut PlayerState,
    pkg: &Package,
    edition: &str,
    battle: Option<(&str, i64, i64)>,
) -> RuleResult {
    if !entered(state) {
        return Ok(());
    }
    for meta in &unlocked_missions(state, pkg, edition) {
        update_mission(state, pkg, meta, battle)?;
    }
    Ok(())
}

pub(crate) fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<(&str, i64, i64)>,
) -> RuleResult<bool> {
    if !mission_active(state, pkg, meta) {
        return Ok(false);
    }
    let saved = saved_value(state, meta).max(0);
    let value = some_or!(edition_progress(state, meta, saved, battle), return Ok(false));
    write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)
}

pub(crate) fn claim_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> bool {
    edition_at(pkg, now, true) == Some(id) && entered(state)
}
