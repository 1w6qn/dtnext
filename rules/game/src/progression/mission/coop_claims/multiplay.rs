use dtnext_rules_core::some_or;
use super::super::*;
use crate::multiplay::{claim_progress, mission_reward_activity, ID};

pub(in super::super) fn claim_one(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> RuleResult {
    if meta.mission_group != ID {
        return Ok(());
    }
    let linked = some_or!(mission_reward_activity(state, pkg, now), return Ok(()));
    if !group.mission_ids.iter().any(|id| id == &meta.id)
        || !group_unlocked(state, group)
        || !conditions_met(state, pkg, meta)
    {
        return Ok(());
    }
    let progress = some_or!(claim_progress(state, pkg, meta), return Ok(()));
    if progress.value < progress.target {
        return Ok(());
    }

    let wallet_token = crate::act9d0::token(pkg, &linked);
    let wallet_shop = pkg
        .activity_info(&linked)
        .and_then(|row| row.str("TemplateShopId"));
    if meta.rewards.iter().any(|reward| {
        reward.item_type == "ACTIVITY_ITEM"
            && (wallet_token != Some(reward.id.as_str())
                || wallet_shop.is_none_or(str::is_empty)
                || !crate::act9d0::rewarding(pkg, &linked, now))
    }) {
        return Err(RuleError::internal(
            "罗德岛防御协议缺少关联活动商店代币配置",
        ));
    }
    grant_mission_rewards(state, pkg, now, &meta.rewards, out, &meta.ty)?;
    common::mark_progress_claimed(state, meta, progress)?;
    out.changed = true;
    complete_rewardless_activity_group(state, ID, group)
}
