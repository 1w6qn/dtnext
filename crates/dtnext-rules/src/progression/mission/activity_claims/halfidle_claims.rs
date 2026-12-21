use super::*;
use crate::activities::missions::halfidle::refresh;
use crate::halfidle::missions::active;

pub(super) fn claim_one(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> RuleResult {
    if !active(state, pkg, now) {
        return Ok(());
    }
    refresh(state, pkg, now)?;
    if claim_refreshed(state, pkg, now, meta, group, out)? {
        refresh(state, pkg, now)?;
    }
    Ok(())
}

pub(super) fn claim_refreshed(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> RuleResult<bool> {
    if !claimable_progress(state, pkg, meta)
        || !activity_reward_window_open(state, pkg, now, meta, group)
    {
        return Ok(false);
    }

    let mut rewards = Vec::new();
    for reward in &meta.rewards {
        if reward.id == crate::halfidle::ELITE_PACK {
            rewards.extend(crate::halfidle::elite_pack_contents(pkg, reward)?);
        } else {
            rewards.push(reward.clone());
        }
    }
    let granted = crate::grant::grant_rewards_with_chars(state, pkg, now, &rewards)?;
    if rewards.iter().any(|reward| {
        !granted
            .items
            .iter()
            .any(|item| item.id == reward.id && item.ty == reward.item_type && item.count >= reward.count)
    }) {
        return Err(RuleError::internal("次生预案任务奖励未完整发放"));
    }
    mark_claimed(state, &meta.ty, &meta.id)?;
    merge_items(&mut out.items, granted.items);
    out.reward_items.extend(granted.reward_items);
    out.changed = true;
    Ok(true)
}
