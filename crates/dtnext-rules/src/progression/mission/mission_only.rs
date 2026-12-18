use super::*;
use dtnext_rules_core::mission::mission_only::GROUP_PATH;
pub use dtnext_rules_core::mission::mission_only::{
    has_entry, record_char_exp, record_gold, refresh, reward_open, ID,
};
pub(crate) use dtnext_rules_core::mission::mission_only::record_battle;
pub(super) use dtnext_rules_core::mission::mission_only::objective_complete;

pub(super) fn task_rewards(
    pkg: &Package,
    meta: &MissionDef,
) -> Result<Vec<RewardBundle>, RuleError> {
    let mut rewards = meta.rewards.clone();
    for reward in &mut rewards {
        // 早期限时任务的奖励 Type 为 NONE，实际入账类型由奖励 ID 指向的内容表决定。
        if matches!(reward.item_type.as_str(), "NONE" | "DEFAULT") {
            reward.item_type = if pkg
                .record(CHARACTER_TABLE, CHARACTER_CONTAINER, &reward.id)
                .is_some()
            {
                "CHAR".to_owned()
            } else {
                dtnext_rules_core::item::item_type_name(pkg, &reward.id).ok_or_else(|| {
                    RuleError::internal(format!("限时任务奖励缺少物品定义：{}", reward.id))
                })?
            };
        }
    }
    Ok(rewards)
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    if let ActivityClaim::Group(group_id) = claim {
        return if group_id == ID {
            confirm_group(state, pkg, now, true)
        } else {
            Ok(MissionOutcome::default())
        };
    }
    if !reward_open(pkg, now) {
        return Ok(MissionOutcome::default());
    }
    confirm_activity_ids(state, pkg, now, ID, claim, DuplicateIds::Keep)
}

pub(super) fn confirm_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    v2: bool,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !reward_open(pkg, now) || state.get_i64(GROUP_PATH).unwrap_or(0) != 0 {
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
    grant_mission_rewards(state, pkg, now, &group.rewards, &mut out, &group.ty, v2)?;
    out.group_rewards = out.reward_items.clone();
    state.set_i64(GROUP_PATH, 1)?;
    out.changed = true;
    Ok(out)
}
