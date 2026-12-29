use super::*;
use dtnext_rules_core::mission::mission_only::GROUP_PATH;
pub use dtnext_rules_core::mission::mission_only::{
    has_entry, record_char_exp, record_gold, refresh, reward_open, ID,
};
pub(crate) use dtnext_rules_core::mission::mission_only::record_battle;
pub(super) use dtnext_rules_core::mission::mission_only::objective_complete;

pub(super) fn confirm_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> RuleResult<MissionOutcome> {
    let mut out = MissionOutcome::default();
    if !reward_open(pkg, now) || state.get_i64_or_zero(GROUP_PATH) != 0 {
        return Ok(out);
    }
    let Some(group) = activity_group(pkg, ID) else {
        return Ok(out);
    };
    if !group_unlocked(state, &group)
        || group.mission_ids.is_empty()
        || !group
            .mission_ids
            .iter()
            .all(|id| state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED)
    {
        return Ok(out);
    }
    grant_mission_rewards(state, pkg, now, &group.rewards, &mut out, &group.ty)?;
    common::mark_group_claimed(state, GROUP_PATH, &mut out)?;
    Ok(out)
}
