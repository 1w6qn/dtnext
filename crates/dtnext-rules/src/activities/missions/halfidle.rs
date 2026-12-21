use dtnext_rules_core::prelude::*;
use super::*;
use crate::halfidle::{
    missions::{active, Progress},
    ID,
};

pub(crate) fn refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if !active(state, pkg, now) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(());
    };
    refresh_group(state, pkg, &group, &missions)
}

pub(crate) fn refresh_group(
    state: &mut PlayerState,
    pkg: &Package,
    group: &GroupDef,
    missions: &[MissionDef],
) -> RuleResult {
    if !group_unlocked(state, group) {
        return Ok(());
    }
    let mut progress = Progress::read(state);
    for meta in missions {
        if !conditions_met(state, pkg, meta)
            || state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        {
            continue;
        }
        let previous = saved_value(state, meta);
        if let Some((target, value)) = progress.task(pkg, meta, previous) {
            set_node(
                state,
                meta,
                MISSION_STATE_ACTIVE,
                target,
                value.max(previous),
            )?;
        }
    }
    progress.save_baselines(state)?;
    ensure_group_marker(state, ID)?;
    complete_rewardless_activity_group(state, ID, group)
}
