//! act3/5/6/7 结算。数值取内容包；未知的服务端计分公式不以参考服公式冒充。
use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{dict, entry, fun_data, grant, text};
use crate::{grant::RewardBundle, RuleError};

pub(super) fn check_stage(
    state: &mut PlayerState,
    package: &Package,
    family: &str,
    id: &str,
) -> Result<(), RuleError> {
    if family == "act6fun" {
        let data = fun_data(package)?
            .table("Act6FunData")
            .ok_or_else(|| RuleError::internal("缺少 Act6FunData"))?;
        let extra = dict(data, "StageAdditionMap", id)
            .ok_or_else(|| RuleError::bad_request("未知的侧视关卡"))?;
        // 官方客户端只按 stages.ContainsKey 判断隐藏关解锁；解锁触发条件尚未恢复。
        if extra.bool("IsHiddenStage") == Some(true)
            && state.get(&["aprilFool", family, "stages", id]).is_none()
        {
            return Err(RuleError::bad_request("隐藏关卡尚未解锁"));
        }
    }
    Ok(())
}

fn stage_rewards(package: &Package, stage: &str) -> Result<Vec<RewardBundle>, RuleError> {
    let record = dict(fun_data(package)?, "Stages", stage)
        .ok_or_else(|| RuleError::internal("愚人节关卡定义缺失"))?;
    Ok(record
        .list("StageDropInfo")
        .map(|list| RewardBundle::from_list(package, list))
        .unwrap_or_default())
}

pub(super) fn finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    family: &str,
    stage: &str,
    report: &Value,
    complete: i64,
    previous: i64,
) -> Result<Value, RuleError> {
    let passed = complete >= 2;
    match family {
        "act3fun" if !passed => {
            // PRTS《四月辑录》2022“狂弹要塞攻略手册”：仅成功通关才计算分数。
            // https://prts.wiki/w/四月辑录#2022
            // 合法失败可以正常结束本场，不写排行榜、不发首通奖励。
            let rank = state
                .get(&["aprilFool", family, "stages", stage, "scores"])
                .filter(Value::is_array)
                .unwrap_or_else(|| json!([]));
            Ok(json!({"result":0,"score":0,"inRank":false,"scoreItem":[0,0,0,0,0,0],"rank":rank}))
        }
        // PRTS 只说明击杀和用时的得分方向，未给出精确系数；客户端也仅恢复出六项形状。
        // 不采用参考服的 kill*1000+(600-time)，也不以零分成功消费已通关的凭证。
        "act3fun" => Err(RuleError::bad_request(
            "弹幕玩法的精确计分系数尚未确认，通关战报未结算",
        )),
        "act5fun" => {
            let mut result = act5(state, package, stage, report, passed)?;
            let rewards = if passed && previous < 2 {
                stage_rewards(package, stage)?
            } else {
                Vec::new()
            };
            let granted = grant(state, package, now, &rewards)?;
            result["reward"] = json!(granted);
            Ok(result)
        }
        "act6fun" => act6(state, package, stage, report, complete),
        "act7fun" => {
            let data = fun_data(package)?
                .table("Act7FunData")
                .ok_or_else(|| RuleError::internal("缺少 Act7FunData"))?;
            let listed = data
                .list("StageRewardList")
                .is_some_and(|list| (0..list.len()).any(|i| list.str(i) == Some(stage)));
            let rewards = if passed && previous < 2 && listed {
                stage_rewards(package, stage)?
            } else {
                Vec::new()
            };
            let granted = grant(state, package, now, &rewards)?;
            Ok(json!({"completeState":complete,"rewards":granted,"unlockedStages":[]}))
        }
        _ => Err(RuleError::bad_request("未知活动结算")),
    }
}

fn extra(report: &Value) -> Option<&serde_json::Map<String, Value>> {
    report
        .pointer("/battleData/stats/extraBattleInfo")
        .and_then(Value::as_object)
}

fn count(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| (0..=i32::MAX as i64).contains(n))
}

fn act5(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    report: &Value,
    passed: bool,
) -> Result<Value, RuleError> {
    let data = fun_data(package)?
        .table("Act5FunData")
        .ok_or_else(|| RuleError::internal("缺少 Act5FunData"))?;
    let constants = data
        .table("ConstData")
        .ok_or_else(|| RuleError::internal("缺少竞猜常量"))?;
    let max_fund = constants
        .i64("MaxFund")
        .filter(|v| *v > 0)
        .ok_or_else(|| RuleError::internal("缺少竞猜金额上限"))?;
    let is_bet = constants.str("BetStageId") == Some(stage);
    let rounds = constants
        .i64(if is_bet {
            "BetRoundNumber"
        } else {
            "StoryRoundNumber"
        })
        .filter(|v| *v > 0)
        .ok_or_else(|| RuleError::internal("缺少竞猜回合数"))?;
    let mut results = BTreeMap::new();
    let mut npc = serde_json::Map::new();
    let mut score = None;
    for (key, value) in extra(report).into_iter().flatten() {
        let parts: Vec<_> = key.split(',').collect();
        match parts.as_slice() {
            ["SIMPLE", "money", amount] => {
                let amount = amount
                    .parse::<i64>()
                    .ok()
                    .filter(|n| (0..=max_fund).contains(n))
                    .ok_or_else(|| RuleError::bad_request("非法竞猜金额"))?;
                if score.replace(amount).is_some() {
                    return Err(RuleError::bad_request("重复的最终竞猜金额"));
                }
            }
            ["DETAILED", "player", round, outcome] if matches!(*outcome, "win" | "lose") => {
                let index = round
                    .parse::<i64>()
                    .ok()
                    .filter(|i| (0..=rounds).contains(i))
                    .ok_or_else(|| RuleError::bad_request("非法竞猜回合"))?;
                if results.insert(index, *outcome == "win").is_some() {
                    return Err(RuleError::bad_request("重复的竞猜回合"));
                }
            }
            ["SIMPLE", id, "win"] if dict(data, "NpcData", id).is_some() => {
                npc.insert(
                    (*id).to_owned(),
                    json!(count(value).ok_or_else(|| RuleError::bad_request("非法 NPC 胜场"))?),
                );
            }
            _ => {}
        }
    }
    if results.len() as i64 > rounds {
        return Err(RuleError::bad_request("竞猜回合数越界"));
    }
    let score = score.ok_or_else(|| RuleError::bad_request("战报缺少最终竞猜金额"))?;
    let wins = results.values().filter(|win| **win).count();
    // 官方日志有 roundIndex；按回合恢复最大连胜。线上 streak 是最大还是末尾连胜尚无抓包。
    let (mut streak, mut max_streak, mut previous) = (0, 0, None);
    for (round, win) in &results {
        if previous.is_some_and(|last| *round != last + 1) {
            streak = 0;
        }
        streak = if *win { streak + 1 } else { 0 };
        max_streak = max_streak.max(streak);
        previous = Some(*round);
    }
    let high = state
        .get_i64(&["aprilFool", "act5fun", "highScore"])
        .unwrap_or(0);
    let is_high = passed && is_bet && score > high;
    if is_high {
        state.set_i64(&["aprilFool", "act5fun", "highScore"], score)?;
    }
    Ok(
        json!({"result":0,"score":score,"isHighScore":is_high,"npcResult":npc,
        "playerResult":{"totalWin":wins,"streak":max_streak,"totalRound":results.len()},"reward":[]}),
    )
}

fn act6(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    report: &Value,
    complete: i64,
) -> Result<Value, RuleError> {
    let pass = report
        .pointer("/battleData/completeTime")
        .and_then(Value::as_i64)
        .filter(|n| *n >= 0)
        .ok_or_else(|| RuleError::bad_request("战报缺少合法耗时"))?;
    let stats = extra(report);
    let coin = super::achievements::coin_count(stats).unwrap_or(0);
    let old = state
        .get_i64(&["aprilFool", "act6fun", "stages", stage, "speedrunning"])
        .unwrap_or(0);
    let previous = state
        .get_i64(&["aprilFool", "act6fun", "stages", stage, "state"])
        .unwrap_or(0);
    let new_record = complete >= 2 && (previous < 2 || pass < old);
    if new_record {
        state.set_i64(
            &["aprilFool", "act6fun", "stages", stage, "speedrunning"],
            pass,
        )?;
    }
    let mut achievements = state
        .get(&["aprilFool", "act6fun", "stages", stage, "achievements"])
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for id in super::achievements::earned(package, stage, complete, pass, stats)? {
        achievements.entry(id).or_insert(json!(1));
    }
    state.set_value(
        &["aprilFool", "act6fun", "stages", stage, "achievements"],
        Value::Object(achievements),
    )?;
    Ok(json!({"completeState":complete,"passSec":pass,"newRecord":new_record,"coin":coin}))
}

pub(super) fn receive_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let id = text(args, "rewardId")?;
    let data = fun_data(package)?
        .table("Act6FunData")
        .ok_or_else(|| RuleError::internal("缺少 Act6FunData"))?;
    let reward = dict(data, "AchievementRewardList", id)
        .ok_or_else(|| RuleError::bad_request("未知成就奖励"))?;
    let mut received = state
        .get(&["aprilFool", "act6fun", "recvList"])
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    if received.iter().any(|v| v.as_str() == Some(id)) {
        return Ok(json!({"items":[]}));
    }
    let mut count = 0;
    for stage in state
        .object_keys(&["aprilFool", "act6fun", "stages"])
        .unwrap_or_default()
    {
        let Some(list) = entry(data, "StageAchievementMap", &stage).and_then(|v| v.list("Value"))
        else {
            continue;
        };
        let known: BTreeSet<_> = (0..list.len())
            .filter_map(|i| list.table(i)?.str("AchievementId"))
            .collect();
        count += state
            .object_keys(&["aprilFool", "act6fun", "stages", &stage, "achievements"])
            .unwrap_or_default()
            .iter()
            .filter(|key| known.contains(key.as_str()))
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
    state.set_value(
        &["aprilFool", "act6fun", "recvList"],
        Value::Array(received),
    )?;
    Ok(json!({"items":items}))
}
