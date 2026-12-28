use dtnext_rules_core::some_or;
use super::*;
use crate::grant::reward_item_without_char;
use dtnext_rules_core::mission::collection::{
    all_operators_maxed, editions, target, training_template, Edition, Milestone, FAMILY, POINT_TYPE,
};
pub use dtnext_rules_core::mission::collection::{
    has_pending_refunds, is_activity, needs_refresh, refresh, take_refunds, Refund,
};

pub(super) fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    edition: &Edition,
    meta: &MissionDef,
    out: &mut MissionOutcome,
) -> RuleResult {
    let target = some_or!(target(meta), return Ok(()));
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
    grant_mission_rewards(state, pkg, now, &meta.rewards, out, ACTIVITY_MISSION_TYPE)?;
    common::mark_progress_claimed(state, meta, MissionProgress { target, value })?;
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
) -> RuleResult<MissionOutcome> {
    let mut out = MissionOutcome::default();
    let editions = editions(pkg);
    let edition = some_or!(editions.iter().find(|edition| edition.id == activity_id), return Ok(out));
    for meta in requested_missions(activity_id, claim, &edition.group, &edition.missions) {
        confirm_mission(state, pkg, now, edition, meta, &mut out)?;
    }
    Ok(out)
}

pub struct GetCollectionReward {
    pub activity_id: String,
    pub index: i64,
}

#[derive(Default)]
pub struct CollectionRewards {
    pub items: Vec<Value>,
}

pub fn get_collection_reward(
    player: crate::PlayerEdit<'_>,
    pkg: &Package,
    now: i64,
    command: GetCollectionReward,
) -> RuleResult<CollectionRewards> {
    let editions = editions(pkg);
    let Some(edition) = editions.iter().find(|edition| edition.id == command.activity_id) else {
        return Ok(CollectionRewards::default());
    };
    let Some(row) = edition.milestones.get(&command.index) else {
        return Ok(CollectionRewards::default());
    };
    let items = take_milestone(player.state, pkg, now, edition, command.index, row)?;
    Ok(CollectionRewards { items: items.iter().map(reward_item_without_char).collect() })
}

pub(super) fn claim_automatic_milestones(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    credited: &[RewardBundle],
    out: &mut MissionOutcome,
) -> RuleResult {
    if !credited
        .iter()
        .any(|item| matches!(item.item_type.as_str(), POINT_TYPE | "ACTIVITY_ITEM"))
    {
        return Ok(());
    }
    for edition in editions(pkg).iter().filter(|edition| edition.automatic) {
        for (&index, row) in &edition.milestones {
            if !credited.iter().any(|item| item.id == row.point_id) {
                continue;
            }
            let granted = take_milestone(state, pkg, now, edition, index, row)?;
            out.reward_items.extend(granted.iter().map(reward_item_without_char));
            merge_items(&mut out.items, granted);
        }
    }
    Ok(())
}

fn take_milestone(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    edition: &Edition,
    index: i64,
    row: &Milestone,
) -> RuleResult<Vec<RewardBundle>> {
    let activity_id = edition.id.as_str();
    let index = index.to_string();
    let history = ["activity", FAMILY, activity_id, "history", &index];
    if !edition.rewards_open(state, now)
        || state.contains(&history)
        || state.get_i64_or_zero(&["activity", FAMILY, activity_id, "point", &row.point_id])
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
    crate::reward_claim::mark(state, &history, json!({"ts": now.to_string()}), "收集活动积分达到领奖档位")?;
    Ok(items)
}
