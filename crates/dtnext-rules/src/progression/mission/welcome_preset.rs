
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};
use dtnext_rules_core::mission::{mission_node, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED};

use crate::open_server::v3;
use super::guide_v3::BUCKET;

/// Build view-only values from current content. Do not feed the projection to
/// claim handlers, state persistence, refresh, or eligibility checks.
pub fn project_managed_welcome_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Option<Value> {
    if !crate::is_managed_maxed_sandbox(state) {
        return None;
    }
    let data = v3::available_data(state, package, now)?;
    let missions = data.list("MissionData")?;
    let groups = data.list("MissionGroupData")?;
    let mut group_view = Map::new();
    for group in (0..groups.len()).filter_map(|i| groups.table(i)).filter_map(|entry| entry.table("Value")) {
        let id = group.str("Id")?;
        group_view.insert(id.to_owned(), json!(1));
    }

    let mut mission_view = Map::new();
    let mut mission_preset = Vec::new();
    for mission in (0..missions.len()).filter_map(|i| missions.table(i)).filter_map(|entry| entry.table("Value")) {
        let id = mission.str("Id")?;
        if !group_view.contains_key(mission.str("MissionGroup")?) { continue; }
        let path = ["mission", "missions", BUCKET, id];
        let raw = state.get(&path);
        let retained = raw.as_ref().is_some_and(|row| {
            let phase = row["state"].as_i64();
            phase == Some(MISSION_STATE_CLAIMED)
                || (phase == Some(MISSION_STATE_ACTIVE)
                    && row.pointer("/progress/0/value").and_then(Value::as_i64).is_some_and(|n| n >= 1))
        });
        let projected = if retained {
            raw?
        } else {
            mission_preset.push(id);
            mission_node(MISSION_STATE_CLAIMED, 1, 1)
        };
        mission_view.insert(id.to_owned(), projected);
    }
    if mission_view.is_empty() { return None; }

    let (check_id, milestone_id) = v3::presentation_default_groups(state);
    let mut checkin = state.get(&["openServerV3","checkIn"]).filter(Value::is_object)
        .unwrap_or_else(|| json!({"groupId":check_id,"history":[]}));
    let check_id = checkin["groupId"].as_str().filter(|id| !id.is_empty()).unwrap_or(check_id).to_owned();
    let check_group = v3::lookup(data,"CheckInData",&check_id)?;
    let check_items = check_group.list("CheckInItemList")?;
    let mut orders = (0..check_items.len()).map(|i| check_items.table(i)?.i64("Order"))
        .collect::<Option<Vec<_>>>()?;
    orders.sort_unstable();
    if orders.is_empty() || !orders.iter().copied().eq(1..=i64::try_from(orders.len()).ok()?) {
        return None;
    }
    let history = checkin["history"].as_array()?;
    let projected_days = (history.len()..orders.len()).collect::<Vec<_>>();
    let mut history = history.clone();
    history.resize(history.len().max(orders.len()), json!(0));
    checkin["groupId"] = json!(check_id);
    checkin["history"] = json!(history);

    let mut milestone = state.get(&["openServerV3","mission","milestone"]).filter(Value::is_object)
        .unwrap_or_else(|| json!({"groupId":milestone_id,"point":0,"got":[]}));
    let milestone_id = milestone["groupId"].as_str().filter(|id| !id.is_empty()).unwrap_or(milestone_id).to_owned();
    let milestone_items = v3::lookup(data,"MilestoneGroupData",&milestone_id)?.list("ItemList")?;
    let true_point = milestone["point"].as_i64()?;
    let mut got = milestone["got"].as_array()?.clone();
    let mut point = true_point;
    let mut milestone_preset = Vec::new();
    for i in 0..milestone_items.len() {
        let item = milestone_items.table(i)?;
        let level = item.i64("Level")?;
        let required = item.i64("PointCnt")?;
        if required < 0 || level < 0 { return None; }
        point = point.max(required);
        // An earned and unclaimed prize must remain available through native UI.
        // Tiers not yet earned only look complete; no claim audit is modified.
        if required > true_point && !got.iter().any(|entry| entry.as_i64() == Some(level)) {
            got.push(json!(level));
            milestone_preset.push(level);
        }
    }
    milestone["groupId"] = json!(milestone_id);
    milestone["point"] = json!(point);
    milestone["got"] = json!(got);

    Some(json!({
        "overlay": {
            "mission":{"missions":{ (BUCKET):mission_view },"missionGroups":group_view},
            "openServerV3":{"checkIn":checkin,"mission":{"milestone":milestone}}
        },
        "provenance":{
            "kind":"managed_local_preset","displayOnly":true,
            "GUIDE_V3":mission_preset,"checkInZeroBased":projected_days,"milestone":milestone_preset
        }
    }))
}
