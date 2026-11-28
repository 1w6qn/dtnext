use super::*;
use crate::halfidle::{
    missions::{active, Progress},
    ID,
};

pub(crate) fn refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    if !active(state, pkg, now) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(());
    };
    refresh_group(state, pkg, &group, &missions)
}

fn refresh_group(
    state: &mut PlayerState,
    pkg: &Package,
    group: &GroupDef,
    missions: &[MissionDef],
) -> Result<(), RuleError> {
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
        let previous = progress_of(state, meta)
            .first()
            .map_or(0, |&(_, value)| value);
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
    if !state.contains(&["mission", "missionGroups", ID]) {
        state.set_i64(&["mission", "missionGroups", ID], 0)?;
    }
    complete_rewardless_activity_group(state, ID, group)
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !active(state, pkg, now) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(out);
    };
    refresh_group(state, pkg, &group, &missions)?;
    let mut one = [String::new()];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(ID, claim, &group, &mut one) {
        if seen.insert(id) {
            if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
                claim_refreshed(state, pkg, now, meta, &group, &mut out)?;
            }
        }
    }
    if out.changed {
        refresh_group(state, pkg, &group, &missions)?;
    }
    Ok(out)
}

pub(super) fn claim_one(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    if !active(state, pkg, now) {
        return Ok(());
    }
    refresh(state, pkg, now)?;
    if claim_refreshed(state, pkg, now, meta, group, out)? {
        refresh(state, pkg, now)?;
    }
    Ok(())
}

fn claim_refreshed(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE
        || !progress_full(state, meta)
        || !conditions_met(state, pkg, meta)
        || !activity_reward_window_open(state, pkg, now, meta, group)
    {
        return Ok(false);
    }

    let mut rewards = Vec::new();
    for reward in &meta.rewards {
        if reward.id == crate::grant::HALFIDLE_ELITE_PACK {
            rewards.extend(crate::grant::halfidle_pack_contents(pkg, reward)?);
        } else {
            rewards.push(reward.clone());
        }
    }
    let granted = crate::grant::grant_rewards_with_chars(state, pkg, now, &rewards)?;
    if rewards.iter().any(|reward| {
        !granted.items.iter().any(|item| {
            item.id == reward.id && item.ty == reward.item_type && item.count >= reward.count
        })
    }) {
        return Err(RuleError::internal("次生预案任务奖励未完整发放"));
    }
    state.set_i64(
        &["mission", "missions", &meta.ty, &meta.id, "state"],
        MISSION_STATE_CLAIMED,
    )?;
    merge_items(&mut out.items, granted.items);
    out.reward_items.extend(granted.reward_items);
    out.changed = true;
    Ok(true)
}
