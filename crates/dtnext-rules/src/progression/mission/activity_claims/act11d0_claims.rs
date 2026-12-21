use super::*;
use crate::act11d0::RERUN;
use crate::activities::missions::act11d0::{inherited_diary, unlocked};

pub(super) fn claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> RuleResult {
    if !unlocked(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
        return Ok(());
    }
    if inherited_diary(meta)
        .is_some_and(|original| state_of(state, ACTIVITY_MISSION_TYPE, &original) == MISSION_STATE_CLAIMED)
    {
        return Ok(());
    }
    if !claimable_progress(state, pkg, meta) {
        return Ok(());
    }
    let mut rewards = Vec::new();
    for reward in &meta.rewards {
        if meta.mission_group == RERUN && reward.item_type == "FURN" {
            rewards.extend(crate::act11d0::replicate_furniture(state, pkg, reward)?);
        } else {
            rewards.push(reward.clone());
        }
    }
    grant_mission_rewards(state, pkg, now, &rewards, out, ACTIVITY_MISSION_TYPE)?;
    mark_claimed(state, ACTIVITY_MISSION_TYPE, &meta.id)?;
    complete_rewardless_activity_group(state, &meta.mission_group, group)?;
    settle_activity_medals(state, pkg, now, ActivityScope::Wolumonde)?;
    out.changed = true;
    Ok(())
}
