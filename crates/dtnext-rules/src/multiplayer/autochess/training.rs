use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::AutoChessData;
use crate::RuleError;

pub fn start(
    state: &mut PlayerState, data: &AutoChessData, now: i64,
    activity_id: &str, version_id: &str, args: &Value, battle_id: &str,
) -> Result<Value, RuleError> {
    let stage_id = args.get("stageId").and_then(Value::as_str)
        .ok_or_else(|| RuleError::bad_request("缺少教程关卡"))?;
    let constants = data.season(activity_id, version_id)
        .and_then(|row| {
            if data.is_legacy() {
                row.get("constData")
            } else {
                row.pointer("/trainingData/trainingConstData")
            }
        })
        .ok_or_else(|| RuleError::internal("missing AutoChess training data"))?;
    if constants.get("trStageId").and_then(Value::as_str) != Some(stage_id) || battle_id.is_empty() {
        return Err(RuleError::bad_request("无效的卫戍协议教程关卡"));
    }
    if let Some(pending) = state.get(&["dnExt", "autochess", "training", "pending"]) {
        if pending.get("activityId").and_then(Value::as_str) == Some(activity_id)
            && pending.get("stageId").and_then(Value::as_str) == Some(stage_id)
        {
            return Ok(json!({"result": 0, "battleId": pending["battleId"]}));
        }
    }
    let login_time = crate::tower::login_time_of(state);
    let pending = json!({
        "activityId": activity_id, "versionId": version_id, "stageId": stage_id,
        "modeId": constants["trainingModeId"], "contentHash": data.content_hash,
        "battleId": battle_id, "loginTime": login_time, "startTs": now,
    });
    state.set_value(&["dnExt", "autochess", "training", "pending"], pending)?;
    Ok(json!({"result": 0, "battleId": battle_id}))
}

fn finish_response() -> Value {
    json!({
        "result": 0, "apFailReturn": 0, "itemReturn": [], "rewards": [],
        "unusualRewards": [], "overrideRewards": [], "additionalRewards": [],
        "diamondMaterialRewards": [], "furnitureRewards": [],
    })
}

pub fn finish(
    state: &mut PlayerState, data: &AutoChessData, now: i64, activity_id: &str, args: &Value,
) -> Result<Value, RuleError> {
    let training = state.get(&["dnExt", "autochess", "training"]).unwrap_or_else(|| json!({}));
    let pending = training.get("pending").or_else(|| training.get("receipt"))
        .ok_or_else(|| RuleError::bad_request("没有待结束的卫戍协议教程"))?;
    if pending.get("activityId").and_then(Value::as_str) != Some(activity_id) {
        return Err(RuleError::bad_request("教程序列不匹配"));
    }
    let encrypted = args.get("data").and_then(Value::as_str)
        .ok_or_else(|| RuleError::bad_request("缺少教程战报"))?;
    let login_time = pending.get("loginTime").and_then(Value::as_i64)
        .ok_or_else(|| RuleError::internal("missing training login time"))?;
    let report = crate::tower::decrypt_battle_data(encrypted, login_time)
        .map_err(|_| RuleError::bad_request("教程战报解密失败"))?;
    if report.get("battleId").and_then(Value::as_str).filter(|id| !id.is_empty())
        != pending.get("battleId").and_then(Value::as_str)
        || report.get("stageId").and_then(Value::as_str)
            .is_some_and(|stage| Some(stage) != pending.get("stageId").and_then(Value::as_str))
    {
        return Err(RuleError::bad_request("教程战报凭证不匹配"));
    }
    let complete = report.get("completeState").and_then(Value::as_i64)
        .filter(|value| (1..=3).contains(value))
        .ok_or_else(|| RuleError::bad_request("教程战报状态非法"))?;
    let battle_id = pending.get("battleId").and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::internal("missing training battle id"))?;
    if !valid_battle_context(args.pointer("/battleData/isCheat"), battle_id) {
        return Err(RuleError::bad_request("教程战报校验失败"));
    }
    if training.get("pending").is_none() {
        if pending.get("completeState").and_then(Value::as_i64) != Some(complete) {
            return Err(RuleError::bad_request("重复教程战报不一致"));
        }
        return Ok(finish_response());
    }
    if now < pending.get("startTs").and_then(Value::as_i64).unwrap_or(now) {
        return Err(RuleError::bad_request("教程业务时间非法"));
    }
    let version = pending.get("versionId").and_then(Value::as_str)
        .ok_or_else(|| RuleError::internal("missing training version"))?;
    if pending.get("contentHash").and_then(Value::as_str) != Some(data.content_hash.as_str())
        || data.season(activity_id, version).is_none()
    {
        return Err(RuleError::bad_request("教程所需内容版本不可用"));
    }
    if complete >= 2 {
        let mode = pending.get("modeId").and_then(Value::as_str)
            .ok_or_else(|| RuleError::internal("missing training mode"))?;
        let root = if data.is_legacy() { "autochessSeason" } else { "autochessPerm" };
        state.set_value(&[root, "trainingModeFin", mode], json!(1))?;
    }
    let mut receipt = pending.clone();
    receipt["completeState"] = json!(complete);
    receipt["finishTs"] = json!(now);
    state.set_value(&["dnExt", "autochess", "training", "receipt"], receipt)?;
    state.remove_value(&["dnExt", "autochess", "training", "pending"])?;
    Ok(finish_response())
}

/// Preserve legacy empty sentinels. Native clients can also send the standard
/// battle context; when present it must match this exact pending battle.
fn valid_battle_context(value: Option<&Value>, battle_id: &str) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(value)) if value.is_empty() || value == "0" => true,
        Some(Value::String(value)) =>
            crate::training_ground::decrypt_is_cheat(value).as_deref() == Some(battle_id),
        Some(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    #[test]
    fn native_context_is_accepted_only_for_the_associated_battle() {
        let encoded = |id: &str| STANDARD.encode(id.bytes().map(|b| b.wrapping_add(7)).collect::<Vec<_>>());
        assert!(valid_battle_context(Some(&json!(encoded("guide-1"))), "guide-1"));
        assert!(!valid_battle_context(Some(&json!(encoded("guide-2"))), "guide-1"));
        assert!(!valid_battle_context(Some(&json!("%%%")), "guide-1"));
        assert!(!valid_battle_context(Some(&json!({"bad":true})), "guide-1"));
    }

    #[test]
    fn legacy_context_sentinels_are_unchanged() {
        for value in [None, Some(json!(null)), Some(json!("")), Some(json!("0"))] {
            assert!(valid_battle_context(value.as_ref(), "guide-1"));
        }
    }
}
