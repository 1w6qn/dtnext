use super::*;
use crate::multiplay::{claim_progress, mission_reward_activity, ID};

pub(super) fn claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    request: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if mission_reward_activity(state, now).is_none() {
        return Ok(out);
    }
    let (group, missions) = activity_missions(pkg, ID)
        .ok_or_else(|| RuleError::internal("罗德岛防御协议缺少活动任务配置"))?;
    let mut one = [String::new()];
    for id in activity_claim_ids(ID, request, &group, &mut one) {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            claim_one(state, pkg, now, meta, &group, &mut out, true)?;
        }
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
    v2: bool,
) -> Result<(), RuleError> {
    if meta.mission_group != ID {
        return Ok(());
    }
    let Some(linked) = mission_reward_activity(state, now) else {
        return Ok(());
    };
    if !group.mission_ids.iter().any(|id| id == &meta.id)
        || !group_unlocked(state, group)
        || !conditions_met(state, pkg, meta)
    {
        return Ok(());
    }
    let Some((target, value)) = claim_progress(state, meta) else {
        return Ok(());
    };
    if value < target {
        return Ok(());
    }

    let wallet_token = crate::act9d0::token(pkg, linked);
    let wallet_shop = pkg
        .record(ACTIVITY_TABLE, "BasicInfo", linked)
        .and_then(|row| row.str("TemplateShopId"));
    if meta.rewards.iter().any(|reward| {
        reward.item_type == "ACTIVITY_ITEM"
            && (wallet_token != Some(reward.id.as_str())
                || wallet_shop.is_none_or(str::is_empty)
                || !crate::act9d0::rewarding(pkg, linked, now))
    }) {
        return Err(RuleError::internal(
            "罗德岛防御协议缺少关联活动商店代币配置",
        ));
    }
    grant_mission_rewards(state, pkg, now, &meta.rewards, out, &meta.ty, v2)?;
    write_node(state, meta, MISSION_STATE_CLAIMED, target, value)?;
    out.changed = true;
    complete_rewardless_activity_group(state, ID, group)
}
