use dtnext_data::{Package, Record};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{achievements, dict, entry, fun_data, grant, text};
use crate::RuleError;

const USER: [&str; 2] = ["aprilFool", "act6fun"];
const PASS: i64 = 2;

fn data(package: &Package) -> Result<Record<'_>, RuleError> {
    fun_data(package)?
        .table("Act6FunData")
        .ok_or_else(|| RuleError::internal("缺少 Act6FunData"))
}

pub(super) fn unlocked(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
) -> Result<bool, RuleError> {
    let data = data(package)?;
    if dict(data, "StageAdditionMap", stage).is_none() {
        return Ok(false);
    }
    let default = data
        .table("ConstData")
        .and_then(|row| row.str("DefaultStage"))
        .ok_or_else(|| RuleError::internal("缺少侧视活动初始关卡"))?;
    if stage == default {
        return Ok(true);
    }

    // 内容包关卡的 UnlockCondition 为空。PRTS 的 2025 关卡页记载
    // 普通路线的前序关卡，AK-S-1 和 AK-S-2 分别从 AK-4 和 AK-7 分支。
    // https://prts.wiki/w/AK-S-1
    // https://prts.wiki/w/AK-S-2
    let previous = match stage {
        "act6fun_02" => "act6fun_01",
        "act6fun_03" => "act6fun_02",
        "act6fun_04" => "act6fun_03",
        "act6fun_05" | "act6fun_s01" => "act6fun_04",
        "act6fun_06" => "act6fun_05",
        "act6fun_07" => "act6fun_06",
        "act6fun_08" | "act6fun_s02" => "act6fun_07",
        _ => return Ok(false),
    };
    Ok(state
        .get_i64(&[USER[0], USER[1], "stages", previous, "state"])
        .is_some_and(|rank| rank >= PASS))
}

pub(super) fn finish(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    report: &Value,
    complete: i64,
) -> Result<Value, RuleError> {
    let elapsed_ms = report
        .pointer("/battleData/completeTime")
        .and_then(Value::as_i64)
        .filter(|n| (0..=i64::from(i32::MAX) * 1000).contains(n))
        .ok_or_else(|| RuleError::bad_request("战报缺少合法耗时"))?;
    // 客户端通过 ParseTimemmSS(int timeInSec) 展示响应耗时和存档最佳耗时。
    let pass_sec = elapsed_ms / 1000;
    let stats = &report["battleData"]["stats"];
    let coin = achievements::coin_count(stats).unwrap_or(0);
    let speedrunning = &[USER[0], USER[1], "stages", stage, "speedrunning"];
    let previous = state
        .get_i64(&[USER[0], USER[1], "stages", stage, "state"])
        .unwrap_or(0);
    let old = state.get_i64(speedrunning).filter(|value| *value >= 0);
    let new_record = complete >= PASS && (previous < PASS || old.is_none_or(|sec| pass_sec < sec));
    let earned = achievements::earned(package, stage, complete, elapsed_ms, stats)?;
    if new_record {
        state.set_i64(speedrunning, pass_sec)?;
    }
    let achievement_path = &[USER[0], USER[1], "stages", stage, "achievements"];
    let mut recorded = state
        .get(achievement_path)
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    for id in earned {
        recorded.entry(id).or_insert(json!(1));
    }
    state.set_value(achievement_path, Value::Object(recorded))?;
    Ok(json!({"completeState":complete,"passSec":pass_sec,"newRecord":new_record,"coin":coin}))
}

pub(super) fn receive_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let id = text(args, "rewardId")?;
    let data = data(package)?;
    let reward = dict(data, "AchievementRewardList", id)
        .ok_or_else(|| RuleError::bad_request("未知成就奖励"))?;
    let received_path = &[USER[0], USER[1], "recvList"];
    let mut received = state
        .get(received_path)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    if received.iter().any(|value| value.as_str() == Some(id)) {
        return Ok(json!({"items":[]}));
    }

    let mut count = 0;
    for stage in state
        .object_keys(&[USER[0], USER[1], "stages"])
        .unwrap_or_default()
    {
        let Some(targets) =
            entry(data, "StageAchievementMap", &stage).and_then(|row| row.list("Value"))
        else {
            continue;
        };
        count += (0..targets.len())
            .filter_map(|index| targets.table(index)?.str("AchievementId"))
            .filter(|id| {
                state
                    .get(&[USER[0], USER[1], "stages", &stage, "achievements", id])
                    .is_some()
            })
            .count() as i64;
    }
    let threshold = reward
        .i64("AchievementCount")
        .filter(|n| *n > 0)
        .ok_or_else(|| RuleError::internal("成就奖励门槛缺失"))?;
    if count < threshold {
        return Err(RuleError::bad_request("成就数量未达到领奖要求"));
    }
    let bundle = reward
        .table("Reward")
        .ok_or_else(|| RuleError::internal("成就奖励配置缺失"))?;
    let items = grant(
        state,
        package,
        now,
        &[RewardBundle::from_record(package, bundle)],
    )?;
    received.push(json!(id));
    state.set_value(received_path, Value::Array(received))?;
    Ok(json!({"items":items}))
}
