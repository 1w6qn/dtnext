use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::{
    ext::{ext_get, ext_remove, ext_set},
    RuleError,
};

pub(super) const PENDING: &str = "guidePending";
pub(super) const RECEIPT: &str = "guideReceipt";

pub(super) fn matching_report(record: &Value, encrypted: &str) -> Option<Value> {
    let report =
        dtnext_rules_core::report::decrypt_battle_data(encrypted, record["loginTime"].as_i64()?).ok()?;
    let (battle_id, rank, _) = dtnext_rules_core::report::report_fields(&report);
    (record["battleId"].as_str() == Some(battle_id.as_str())
        && (1..=3).contains(&rank)
        && report["stageId"]
            .as_str()
            .is_none_or(|id| record["stageId"] == id))
    .then_some(report)
}

pub(super) fn cached_response(
    state: &mut PlayerState,
    receipt: &[&str],
    encrypted: &str,
) -> Option<Value> {
    let record = ext_get(state, receipt)?;
    matching_report(&record, encrypted)?;
    Some(record["response"].clone())
}

pub(super) fn has_cheat_flag(report: &Value, args: &Value) -> bool {
    [report, args].into_iter().any(|input| {
        let flag = &input["battleData"]["isCheat"];
        flag == true
            || flag.as_i64().is_some_and(|number| number != 0)
            || flag
                .as_str()
                .is_some_and(|text| !text.is_empty() && text != "0")
    })
}

pub(super) fn save_response(
    state: &mut PlayerState,
    pending_path: &[&str],
    receipt_path: &[&str],
    mut pending: Value,
    settlement: Value,
    first_clear_rewards: Vec<Value>,
) -> Result<Value, RuleError> {
    let response = json!({
        "result": 0, "data": settlement, "rewards": [], "unusualRewards": [],
        "additionalRewards": [], "overrideRewards": [], "diamondMaterialRewards": first_clear_rewards,
        "furnitureRewards": [], "itemReturn": [], "apFailReturn": 0,
    });
    pending["response"] = response.clone();
    ext_set(state, receipt_path, pending)?;
    ext_remove(state, pending_path)?;
    Ok(response)
}
