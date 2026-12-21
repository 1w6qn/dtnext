use dtnext_rules_core::prelude::*;
use dtnext_rules_core::{
    reward::RewardBundle,
    stage::{STAGES_CONTAINER, STAGE_TABLE},
};

use crate::{
    ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64},
    GrantedItem, RuleError,
};

pub(super) const GUIDE_PENDING: &str = "guidePending";
pub(super) const GUIDE_RECEIPT: &str = "guideReceipt";
pub(super) const MULTI_PENDING: &str = "multiPending";
pub(super) const MULTI_RECEIPT: &str = "multiReceipt";

pub(super) fn next_battle_id(
    state: &mut PlayerState,
    namespace: &str,
    uid: &str,
) -> RuleResult<String> {
    let path = [namespace, "sequence"];
    let sequence = ext_get_i64(state, &path)
        .unwrap_or(0).checked_add(1).or_internal("促融共竞战斗序号超限")?;
    ext_set_i64(state, &path, sequence)?;
    Ok(format!("{namespace}:{uid}:{sequence}"))
}

pub(super) fn increment(state: &mut PlayerState, path: &[&str]) -> RuleResult {
    let count = state.get_i64_or_zero(path).saturating_add(1);
    state.set_i64(path, count)?;
    Ok(())
}

pub(super) fn claimed_milestones(state: &mut PlayerState, path: &[&str]) -> RuleResult<Vec<String>> {
    let claimed = some_or!(state.get(path), return Ok(Vec::new()));
    serde_json::from_value(claimed)
        .map_err(|_| RuleError::internal("促融共竞里程碑领取记录无效"))
}

pub(super) fn grant_first_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
) -> RuleResult<Option<GrantedItem>> {
    let Some(count) = package
        .record(STAGE_TABLE, STAGES_CONTAINER, stage)
        .and_then(|row| row.i64("DiamondOnceDrop"))
        .filter(|&count| count > 0)
    else {
        return Ok(None);
    };
    let reward = RewardBundle::new("4002", count, "DIAMOND");
    RuleError::internal_if(!crate::grant_reward(state, Some(package), now, &reward)?, "无法发放促融共竞首通奖励")?;
    Ok(Some(GrantedItem {
        id: reward.id,
        count: reward.count,
        ty: reward.item_type,
    }))
}

pub(super) fn string<'a>(args: &'a Value, name: &str) -> RuleResult<&'a str> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("缺少或无效的促融共竞参数 {name}")))
}

pub(super) fn recent_partner(
    state: &mut PlayerState,
    receipt_path: &[&str],
    args: &Value,
) -> RuleResult<(String, String)> {
    let receipt = ext_get(state, receipt_path)
        .filter(|row| {
            args["sceneId"]
                .as_str()
                .is_none_or(|scene| row["sceneId"] == scene)
        }).or_bad_request("没有可操作的促融共竞协作者记录")?;
    Ok((
        string(&receipt, "sceneId")?.to_owned(),
        string(&receipt, "partnerUid")?.to_owned(),
    ))
}

pub(super) fn cached_multi_response(
    state: &mut PlayerState,
    receipt_path: &[&str],
    pending: Option<&Value>,
    scene: Option<&str>,
    attach_to: Option<&str>,
) -> RuleResult<Option<Value>> {
    let Some(receipt) = ext_get(state, receipt_path)
        .filter(|row| scene.map_or_else(|| pending.is_none(), |id| row["sceneId"] == id))
    else {
        return Ok(None);
    };
    let data = receipt["response"].get("data").or_internal("促融共竞对局回执缺少结算数据")?;
    let mut response = json!({"data":data});
    if let Some(activity) = attach_to {
        crate::system_push::attach_scene(
            state,
            activity,
            string(&receipt, "sceneId")?,
            &mut response,
        )?;
    }
    Ok(Some(response))
}

pub(super) fn save_match(
    state: &mut PlayerState, receipt_path: &[&str], scene: &str, partner: &Value,
    data: Value, medals: Vec<String>,
) -> RuleResult<Value> {
    let response = json!({"data":data});
    let receipt = json!({"sceneId":scene,"partnerUid":partner,"response":response});
    ext_set(state, receipt_path, receipt)?;
    crate::system_push::enqueue_medals(state, medals)?;
    Ok(response)
}

pub(super) fn matching_report(record: &Value, encrypted: &str) -> Option<Value> {
    let report =
        dtnext_rules_core::report::decrypt_battle_data(encrypted, record["loginTime"].as_i64()?)
            .ok()?;
    let (battle_id, rank, _) = dtnext_rules_core::report::report_fields(&report);
    (record["battleId"].as_str() == Some(battle_id.as_str())
        && (1..=3).contains(&rank)
        && report["stageId"]
            .as_str()
            .is_none_or(|id| record["stageId"] == id))
    .then_some(report)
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

pub(super) fn finish_training(
    state: &mut PlayerState,
    pending_path: &[&str],
    receipt_path: &[&str],
    encrypted: &str,
    validate: impl FnOnce(Option<Value>) -> RuleResult<Value>,
    settle: impl FnOnce(&mut PlayerState, &Value) -> RuleResult<(Value, Option<GrantedItem>)>,
) -> RuleResult<Value> {
    if let Some(mut record) = ext_get(state, receipt_path)
        .filter(|record| matching_report(record, encrypted).is_some())
    {
        if let Some(response) = record.get_mut("response") {
            return Ok(response.take());
        }
    }
    let mut pending = validate(ext_get(state, pending_path))?;
    let (settlement, first_clear) = settle(state, &pending)?;
    let first_clear_rewards = first_clear.as_slice();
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
