use super::*;
use crate::act11d0::{edition_at, RERUN};
use crate::activities::missions::act11d0::{inherited_diary, refresh_wolumonde, unlocked};

pub(super) fn confirm_wolumonde_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim_request: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if edition_at(pkg, now, true) != Some(activity_id) || !unlocked(state) {
        return Ok(out);
    }
    let Some(group) = activity_group(pkg, activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let ids = activity_claim_ids(activity_id, claim_request, &group, &mut one);
    if !ids.iter().any(|id| group.mission_ids.contains(id)) {
        return Ok(out);
    }
    refresh_wolumonde(state, pkg, now)?;
    let mut seen = HashSet::new();
    for id in ids
        .iter()
        .filter(|id| group.mission_ids.contains(id) && seen.insert(*id))
    {
        if let Some(meta) = activity_mission(pkg, id).filter(|meta| meta.mission_group == activity_id) {
            claim(state, pkg, now, &meta, &group, &mut out)?;
        }
    }
    Ok(out)
}

pub(super) fn claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    if !unlocked(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
        return Ok(());
    }
    if inherited_diary(meta)
        .is_some_and(|original| state_of(state, ACTIVITY_MISSION_TYPE, &original) == MISSION_STATE_CLAIMED)
    {
        return Ok(());
    }
    if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE
        || !progress_full(state, meta)
        || !conditions_met(state, pkg, meta)
    {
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
    grant_mission_rewards(state, pkg, now, &rewards, out, ACTIVITY_MISSION_TYPE, true)?;
    mark_claimed(state, ACTIVITY_MISSION_TYPE, &meta.id)?;
    complete_rewardless_activity_group(state, &meta.mission_group, group)?;
    crate::medal_progress::settle_wolumonde_medals(state, pkg, now)?;
    out.changed = true;
    Ok(())
}
