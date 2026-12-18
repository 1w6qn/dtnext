use super::*;
use dtnext_rules_core::mission::collection::{
    all_operators_maxed, editions, target, training_template, Edition, Milestone, FAMILY, POINT_TYPE,
};
pub use dtnext_rules_core::mission::collection::{
    has_pending_refunds, is_activity, needs_refresh, refresh, take_refunds, Refund,
};
pub(crate) use dtnext_rules_core::mission::collection::{
    active_rlv2_editions, advance, advance_in_activity, grant_points, historical_daily_point,
    record_operator, OperatorEvent,
};

pub(super) fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    let editions = editions(pkg);
    let Some(edition) = editions
        .iter()
        .find(|edition| edition.id == meta.mission_group)
    else {
        return Ok(());
    };
    let Some(target) = target(meta) else {
        return Ok(());
    };
    if !edition.rewards_open(state, now)
        || !group_unlocked(state, &edition.group)
        || !edition.group.mission_ids.contains(&meta.id)
        || state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) != MISSION_STATE_ACTIVE
        || !conditions_met(state, pkg, meta)
        || (edition.automatic && edition.all_milestones_claimed(state))
    {
        return Ok(());
    }
    let mut value = saved_value(state, meta).max(0);
    if edition.id == "act9d4"
        && value < target
        && training_template(meta)
        && all_operators_maxed(state, pkg)
    {
        value = target;
    }
    if value < target {
        return Ok(());
    }
    grant_mission_rewards(
        state,
        pkg,
        now,
        &meta.rewards,
        out,
        ACTIVITY_MISSION_TYPE,
        true,
    )?;
    write_node(state, meta, MISSION_STATE_CLAIMED, target, value)?;
    complete_rewardless_activity_group(state, &edition.id, &edition.group)?;
    out.changed = true;
    Ok(())
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let editions = editions(pkg);
    let Some(edition) = editions.iter().find(|edition| edition.id == activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    for id in activity_claim_ids(activity_id, claim, &edition.group, &mut one) {
        if let Some(meta) = edition.missions.iter().find(|meta| meta.id == *id) {
            confirm_mission(state, pkg, now, meta, &mut out)?;
        }
    }
    Ok(out)
}

pub fn claim_milestone(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    index: i64,
) -> Result<Vec<Value>, RuleError> {
    let editions = editions(pkg);
    let Some(edition) = editions.iter().find(|edition| edition.id == activity_id) else {
        return Ok(Vec::new());
    };
    let Some(row) = edition.milestones.get(&index) else {
        return Ok(Vec::new());
    };
    let items = take_milestone(state, pkg, now, edition, index, row)?;
    Ok(items.iter().map(reward_item).collect())
}

pub(super) fn claim_automatic_milestones(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    credited: &[GrantedItem],
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    if !credited
        .iter()
        .any(|item| matches!(item.ty.as_str(), POINT_TYPE | "ACTIVITY_ITEM"))
    {
        return Ok(());
    }
    for edition in editions(pkg).iter().filter(|edition| edition.automatic) {
        for (&index, row) in &edition.milestones {
            if !credited.iter().any(|item| item.id == row.point_id) {
                continue;
            }
            let granted = take_milestone(state, pkg, now, edition, index, row)?;
            out.reward_items.extend(granted.iter().map(reward_item));
            merge_items(&mut out.items, granted);
        }
    }
    Ok(())
}

fn reward_item(item: &GrantedItem) -> Value {
    json!({"id": item.id, "count": item.count, "type": item.ty, "charGet": null})
}

fn take_milestone(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    edition: &Edition,
    index: i64,
    row: &Milestone,
) -> Result<Vec<GrantedItem>, RuleError> {
    let activity_id = edition.id.as_str();
    let index = index.to_string();
    let history = ["activity", FAMILY, activity_id, "history", &index];
    if !edition.rewards_open(state, now)
        || state.contains(&history)
        || state
            .get_i64(&["activity", FAMILY, activity_id, "point", &row.point_id])
            .unwrap_or(0)
            < row.threshold
    {
        return Ok(Vec::new());
    }
    let rewards = std::slice::from_ref(&row.reward);
    let items = crate::grant::grant_activity_rewards(
        state,
        pkg,
        now,
        activity_id,
        rewards,
        Some(&edition.expiries),
    )?;
    state.set_value(&history, json!({"ts": now.to_string()}))?;
    Ok(items)
}
