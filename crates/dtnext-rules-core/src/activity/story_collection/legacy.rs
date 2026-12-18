//! 旧故事集的里程碑状态和代币入账。

use dtnext_state::PlayerState;
use serde_json::json;

use crate::reward::RewardBundle;
use crate::RuleError;

pub const PARTITION: &str = "TYPE_ACT4D0";

pub fn init(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    let root = ["activity", PARTITION, id];
    if !state.get(&root).is_some_and(|entry| entry.is_object()) {
        state.set_value(
            &root,
            json!({ "milestone": { "point": 0, "rewards": {} }, "story": {} }),
        )?;
        return Ok(());
    }
    let point = ["activity", PARTITION, id, "milestone", "point"];
    if state.get_i64(&point).is_none() {
        state.set_i64(&point, 0)?;
    }
    for path in [
        &["activity", PARTITION, id, "milestone", "rewards"][..],
        &["activity", PARTITION, id, "story"][..],
    ] {
        if !state.get(path).is_some_and(|entry| entry.is_object()) {
            state.set_value(path, json!({}))?;
        }
    }
    Ok(())
}

pub fn point_total(state: &mut PlayerState, id: &str) -> i64 {
    state
        .get_i64(&["activity", PARTITION, id, "milestone", "point"])
        .unwrap_or(0)
}

pub fn currency_activity(item_id: &str) -> Option<&'static str> {
    match item_id {
        "act4d0_intelligencepoint" => Some("act4d0"),
        "act6d5_point_firecracker" => Some("act6d5"),
        "act7d5_point_coupon" => Some("act7d5"),
        _ => None,
    }
}

pub(super) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let Some(id) = currency_activity(&reward.id) else {
        return Ok(false);
    };
    init(state, id)?;
    let total = point_total(state, id)
        .saturating_add(reward.count)
        .min(i64::from(i32::MAX));
    state.set_i64(&["activity", PARTITION, id, "milestone", "point"], total)?;
    Ok(true)
}
