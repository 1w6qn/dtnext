
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};
use dtnext_rules_core::mission::{
    daily_mission_group, load_group, mission_index, mission_node, period_rewards_for_group,
    progress_full, target_of, MissionTarget, RewardPeriod, MISSION_STATE_ACTIVE,
    MISSION_STATE_CLAIMED, MISSION_TABLE,
};

/// Presentation-only projection of same-package standard account missions.
/// Unrecognized or closed entries stay on their unmodified native projection.
pub fn project_managed_standard_missions(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Option<Value> {
    if !crate::is_managed_maxed_sandbox(state) { return None; }
    let index = mission_index(package);
    let daily_group = daily_mission_group(package, now);
    let daily = load_group(package, &daily_group).filter(|def| def.is_open(now));
    let mut buckets = Map::new();
    let mut groups = Map::new();
    let mut projected = Vec::new();
    let mut grouped = std::collections::BTreeSet::new();

    let ids = package.keys(MISSION_TABLE, "Missions")?;
    for id in ids.iter().map(String::as_str).chain(
        daily.iter().flat_map(|group| group.mission_ids.iter().map(String::as_str))
    ) {
        let Some(meta) = index.definition(id) else { continue };
        let bucket = meta.ty.as_str();
        if !matches!(bucket, "GUIDE"|"MAIN"|"SUB"|"DAILY"|"WEEKLY") { continue; }
        // Cross-domain seasonal tasks have their own native state and receipts.
        if crate::activities::missions::mainss::permanent_activity(package, &meta).is_some()
            || (meta.count_end_ts > 0 && meta.count_end_ts < now) { continue; }
        let group = &meta.mission_group;
        if bucket == "DAILY" {
            if !daily.as_ref().is_some_and(|def| def.mission_ids.iter().any(|member| member == id)) { continue; }
        } else if !group.is_empty() && !load_group(package, group).is_some_and(|def| def.is_open(now)) {
            continue;
        }
        let rows = buckets.entry(bucket.to_owned()).or_insert_with(|| json!({})).as_object_mut()?;
        if rows.contains_key(id) { continue; }
        let raw = state.get(&["mission","missions",bucket,id]);
        if !group.is_empty() { grouped.insert(group.to_owned()); }
        let native_state = raw.as_ref().and_then(|row| row["state"].as_i64());
        if native_state == Some(MISSION_STATE_CLAIMED)
            || (native_state == Some(MISSION_STATE_ACTIVE) && progress_full(state,&meta))
        {
            continue;
        }
        let target = target_of(&meta);
        let needed = MissionTarget::new(&meta,target).required();
        if needed <= 0 || target <= 0 { continue; }
        rows.insert(id.to_owned(), mission_node(MISSION_STATE_CLAIMED,target,needed));
        projected.push(json!([bucket,id]));
    }
    for id in grouped {
        let Some(group) = load_group(package,&id) else { continue };
        if group.mission_ids.is_empty() || state.get_i64(&["mission","missionGroups",&id]) == Some(1) {
            continue;
        }
        let mut has_display_only = false;
        let mut has_earnable = false;
        let all_accounted = group.mission_ids.iter().all(|id| {
            let Some(meta) = index.definition(id) else { return false; };
            if state.get_i64(&["mission","missions",&meta.ty,id,"state"]) == Some(MISSION_STATE_CLAIMED) {
                return true;
            }
            if buckets.get(&meta.ty).is_some_and(|rows| rows.get(id).is_some()) {
                has_display_only = true;
                return true;
            }
            if state.get_i64(&["mission","missions",&meta.ty,id,"state"]) == Some(MISSION_STATE_ACTIVE)
                && progress_full(state,&meta)
            {
                has_earnable = true;
                return true;
            }
            false
        });
        // Do not mark genuinely ready group rewards as collected or mask tasks
        // for which the true record already exposes the claim action.
        if all_accounted && has_display_only && !has_earnable {
            groups.insert(id,json!(1));
        }
    }

    let mut rewards = Map::new();
    let mut tiers = Vec::new();
    for weekly in [false,true] {
        let period = RewardPeriod::current(package,now,weekly);
        if period.group.is_empty() { continue; }
        let mut reserve = state.get_i64(&period.balance()).unwrap_or(0).max(0);
        let mut next = Map::new();
        let mut blocked = false;
        for (_,reward) in period_rewards_for_group(package,weekly,&period.group,now) {
            if reward.cost < 0 { continue; }
            let real = state.get_i64(&["mission","missionRewards","rewards",period.bucket,&reward.id]).unwrap_or(0);
            if real != 0 { continue; }
            if !blocked && reserve >= reward.cost {
                reserve -= reward.cost;
                continue;
            }
            // Real points are a spend-down balance. Keep enough successive
            // real tiers available; project only the not-yet-earned suffix.
            blocked = true;
            tiers.push(json!([period.bucket,reward.id]));
            next.insert(reward.id,json!(1));
        }
        if !next.is_empty() { rewards.insert(period.bucket.to_string(),json!(next)); }
    }
    Some(json!({
        "overlay":{"mission":{"missions":buckets,"missionGroups":groups,"missionRewards":{"rewards":rewards}}},
        "provenance":{"kind":"managed_local_preset","displayOnly":true,"missionNodes":projected,"periodTiers":tiers}
    }))
}
