use super::*;
use crate::act5d0::{accessible, edition_at, token_id};

pub(super) fn claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> RuleResult {
    let id = &meta.mission_group;
    if edition_at(pkg, now, true) != Some(id.as_str())
        || !accessible(state)
        || !group.mission_ids.contains(&meta.id)
        || !group_unlocked(state, group)
        || !claimable_progress(state, pkg, meta)
    {
        return Ok(());
    }
    let [reward] = meta.rewards.as_slice() else {
        return Err(RuleError::internal("喧闹法则评定奖励配置无效"));
    };
    if token_id(id) != Some(reward.id.as_str()) || reward.item_type != "ACTIVITY_ITEM" {
        return Err(RuleError::internal("喧闹法则评定奖励不是当期终极企鹅勋章"));
    }
    crate::act5d0::add_points(state, id, reward.count)?;
    mark_claimed(state, ACTIVITY_MISSION_TYPE, &meta.id)?;
    complete_rewardless_activity_group(state, id, group)?;

    crate::grant::record_item(&mut out.items, &mut out.reward_items, reward.clone());
    out.changed = true;
    Ok(())
}
