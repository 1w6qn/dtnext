use dtnext_rules_core::prelude::*;

use crate::{
    ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64},
    RewardBundle, RuleError,
};

pub(super) const GUIDE_PENDING: &str = "guidePending";
pub(super) const GUIDE_RECEIPT: &str = "guideReceipt";
pub(super) const MULTI_PENDING: &str = "multiPending";
pub(super) const MULTI_RECEIPT: &str = "multiReceipt";

fn next_battle_id(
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

pub(super) fn start<'a>(
    state: &mut PlayerState,
    root: &[&str],
    uid: &str,
    now: i64,
    args: &Value,
    training: bool,
    open_mode: impl FnOnce(&mut PlayerState, &str) -> RuleResult<Option<&'a str>>,
    record_start: impl FnOnce(&mut PlayerState, &str, &mut Value) -> RuleResult,
) -> RuleResult<Value> {
    let blocked = || json!({"result":1,"battleId":""});
    let started = |id: &str| json!({"result":0,"battleId":id});
    let key = if training { GUIDE_PENDING } else { MULTI_PENDING };
    let pending_path = [root, &[key]].concat();
    let pending = ext_get(state, &pending_path);
    let (scene, partner) = if training {
        ("", "")
    } else {
        let scene = string(args, "sceneId")?;
        // 会话结束后网关只传场景 ID，仍可取回原战斗号。
        if let Some(row) = pending.as_ref().filter(|row| row["sceneId"] == scene) {
            if args.get("stageId").is_some()
                && (row["stageId"] != args["stageId"] || row["partnerUid"] != args["partnerUid"])
            {
                return Ok(blocked());
            }
            return Ok(started(string(row, "battleId")?));
        }
        if args.get("stageId").is_none()
            || ext_get(state, &[root, &[MULTI_RECEIPT]].concat()).is_some_and(|row| row["sceneId"] == scene)
        {
            return Ok(blocked());
        }
        let partner = string(args, "partnerUid")?;
        if partner == uid {
            return Ok(blocked());
        }
        (scene, partner)
    };
    let stage = string(args, "stageId")?;
    let Some(mode) = open_mode(state, stage)? else {
        return Ok(blocked());
    };
    if !training && args["modeId"] != mode {
        return Ok(blocked());
    }
    let login_time = dtnext_rules_core::report::login_time_of(state);
    if let Some(row) = pending.filter(|row| {
        training && row["stageId"] == stage && row["loginTime"] == login_time
    }) {
        return Ok(started(string(&row, "battleId")?));
    }
    let battle_id = next_battle_id(state, root[0], uid)?;
    let mut pending = json!({
        "battleId":battle_id,"stageId":stage,"modeId":mode,"sceneId":scene,
        "partnerUid":partner,"loginTime":login_time,"startTs":now,"mentor":args["mentor"]==true,
    });
    record_start(state, stage, &mut pending)?;
    ext_set(state, &pending_path, pending)?;
    Ok(started(&battle_id))
}

fn progress_number(value: &Value) -> Option<(f64, bool)> {
    if let Some(number) = value.as_f64() {
        return Some((number, false));
    }
    let text = value.as_str()?.trim();
    let percent = text.strip_suffix('%');
    let number = percent.unwrap_or(text).trim_end().parse::<f64>().ok()?;
    number.is_finite().then_some((number, percent.is_some()))
}

pub(super) fn same_progress(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    let (Some(a), Some(b)) = (a.as_array(), b.as_array()) else {
        return false;
    };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| {
        a == b || progress_number(a).is_some_and(|value| Some(value) == progress_number(b))
    })
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TargetProgress {
    complete: bool,
    progress_show: [String; 2],
    progress_value: [f64; 2],
}

pub(super) struct NormalResult {
    pub score: i64,
    pub fail_tip: bool,
    pub targets: Vec<TargetProgress>,
}

pub(super) fn normal_result(data: &Value, gave_up: bool) -> RuleResult<NormalResult> {
    let raw: &[Value] = if gave_up {
        &[]
    } else {
        data["targets"].as_array().filter(|rows| rows.len() <= 3)
            .or_bad_request("无效的促融共竞项目目标")?
    };
    let mut targets = Vec::with_capacity(3);
    let mut completed = 0;
    for row in raw {
        let complete = row["complete"].as_bool().or_bad_request("无效的促融共竞目标完成状态")?;
        let mut target = TargetProgress { complete, ..Default::default() };
        let progress = row["progress"].as_array().or_bad_request("无效的促融共竞目标进度")?;
        for (index, value) in progress.iter().take(2).enumerate() {
            let number = progress_number(value).map_or(0.0, |(number, _)| number);
            target.progress_show[index] = match value {
                Value::String(text) => text.clone(),
                Value::Number(_) => number.to_string(),
                _ => return Err(RuleError::bad_request("无效的促融共竞目标进度")),
            };
            target.progress_value[index] = number;
        }
        completed += i64::from(complete);
        targets.push(target);
    }
    let fail_tip = data["fail"].i64_or_zero() >= 2;
    let score = (completed - i64::from(fail_tip)).max(0);
    Ok(NormalResult { score, fail_tip, targets })
}

pub(super) fn football_result(data: &Value, gave_up: bool) -> RuleResult<([i64; 2], i64)> {
    if gave_up {
        return Ok(([0, 0], 0));
    }
    let goal = data["goal"].as_array().filter(|goal| goal.len() == 2)
        .or_bad_request("无效的促融共竞足球成绩")?;
    let goals = |value: &Value| value.as_i64()
        .filter(|value| (0..=i64::from(i32::MAX)).contains(value))
        .or_bad_request("无效的促融共竞进球数");
    let mine = goals(&goal[0])?;
    let other = goals(&goal[1])?;
    Ok(([mine, other], (mine - other).max(0)))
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
) -> RuleResult<Option<RewardBundle>> {
    let Some(count) = package
        .stage(stage)
        .and_then(|row| row.i64("DiamondOnceDrop"))
        .filter(|&count| count > 0)
    else {
        return Ok(None);
    };
    let reward = RewardBundle::new("4002", count, "DIAMOND");
    RuleError::internal_if(!crate::grant_reward(state, Some(package), now, &reward)?, "无法发放促融共竞首通奖励")?;
    Ok(Some(reward))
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
    settle: impl FnOnce(&mut PlayerState, &Value) -> RuleResult<(Value, Option<RewardBundle>)>,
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
