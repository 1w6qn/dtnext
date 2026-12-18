use super::*;
use crate::act5d0::{accessible, edition_at, token_id};

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
    request: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if edition_at(pkg, now, true) != Some(id) || !accessible(state) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let ids = activity_claim_ids(id, request, &group, &mut one);
    for id in ids {
        if let Some(meta) = missions.iter().find(|meta| &meta.id == id) {
            claim(state, pkg, now, meta, &group, &mut out)?;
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
    let id = &meta.mission_group;
    if edition_at(pkg, now, true) != Some(id.as_str())
        || !accessible(state)
        || !group.mission_ids.contains(&meta.id)
        || !group_unlocked(state, group)
        || state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE
        || !progress_full(state, meta)
        || !conditions_met(state, pkg, meta)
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

    let item = GrantedItem {
        id: reward.id.clone(),
        count: reward.count,
        ty: reward.item_type.clone(),
    };
    out.reward_items.push(json!({
        "id": item.id, "count": item.count, "type": item.ty, "charGet": null,
    }));
    merge_items(&mut out.items, vec![item]);
    out.changed = true;
    Ok(())
}
