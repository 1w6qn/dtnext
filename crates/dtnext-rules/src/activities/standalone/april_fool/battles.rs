//! 狂弹要塞、泰拉投资大师课与黑色博士坠落的战斗结算。
use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{dict, entry, fun_data, grant, stage_state};
use crate::RuleError;

const RANK_SIZE: usize = 20;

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
) -> Result<(Value, i64), RuleError> {
    match family {
        "act3fun" => Ok((
            act3(state, package, now, stage, report, complete, previous)?,
            complete,
        )),
        "act5fun" => act5(state, package, now, stage, report, complete, previous),
        "act7fun" => {
            let data = fun_data(package)?
                .table("Act7FunData")
                .ok_or_else(|| RuleError::internal("缺少 Act7FunData"))?;
            let listed = data
                .list("StageRewardList")
                .is_some_and(|list| (0..list.len()).any(|i| list.str(i) == Some(stage)));
            let rewards = if complete >= 2 && previous < 2 && listed {
                stage_rewards(package, stage)?
            } else {
                Vec::new()
            };
            let granted = grant(state, package, now, &rewards)?;
            Ok((
                json!({"completeState":complete,"rewards":granted}),
                complete,
            ))
        }
        _ => Err(RuleError::bad_request("未知活动结算")),
    }
}

fn act3(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    report: &Value,
    complete: i64,
    previous: i64,
) -> Result<Value, RuleError> {
    let path = ["aprilFool", "act3fun", "stages", stage, "scores"];
    let mut scores: Vec<_> = state
        .get(&path)
        .and_then(|v| v.as_array().cloned())
        .into_iter()
        .flatten()
        .filter_map(|v| count(&v))
        .collect();
    let fixed = entry(fun_data(package)?, "ScoreDict", stage)
        .and_then(|row| row.list("Value"))
        .ok_or_else(|| RuleError::internal("狂弹要塞缺少关卡排行榜"))?;
    let fixed: Vec<_> = (0..fixed.len())
        .filter_map(|i| fixed.table(i)?.i64("PlayerScore"))
        .collect();

    let mut breakdown = [0; 6];
    let mut score = 0;
    let mut in_rank = false;
    if complete >= 2 {
        let kills = report
            .pointer("/battleData/stats/killedEnemiesCnt")
            .and_then(count)
            .unwrap_or_else(|| dtnext_rules_core::report::report_fields(report).2);
        let elapsed = report.pointer("/battleData/completeTime").and_then(count);
        let enemies = kills.saturating_sub(1).clamp(0, 1_000_000);
        // 每关只有一个关底 Boss，击破它才通关。按公开规则用击杀与时间拟合官服分数。
        let time_score = elapsed.map_or(0, |ms| (25_000 - ms / 20).max(0));
        breakdown = [
            enemies,
            enemies * 1_000,
            1,
            10_000,
            elapsed.unwrap_or(0) / 1_000,
            time_score,
        ];
        score = breakdown[1] + breakdown[3] + breakdown[5];
        in_rank = scores
            .iter()
            .chain(&fixed)
            .filter(|&&other| other >= score)
            .count()
            < RANK_SIZE;
        scores.push(score);
        scores.sort_unstable_by(|a, b| b.cmp(a));
        scores.truncate(RANK_SIZE);
        state.set_value(&path, json!(scores))?;
    }
    // Lua 会合并这部分个人成绩和内容包静态榜。相同分数按已有成绩优先。
    scores.sort_unstable_by(|a, b| b.cmp(a));
    let rank = scores
        .iter()
        .enumerate()
        .take_while(|(i, score)| {
            i + fixed.iter().filter(|other| *other >= *score).count() < RANK_SIZE
        })
        .map(|(_, score)| *score)
        .collect::<Vec<_>>();
    let first_rewards = if complete >= 2 && previous < 2 {
        grant(state, package, now, &stage_rewards(package, stage)?)?
    } else {
        Vec::new()
    };
    Ok(
        json!({"score":score,"inRank":in_rank,"scoreItem":breakdown,"rank":rank,"firstRewards":first_rewards}),
    )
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

fn bet_data(
    package: &Package,
) -> Result<(dtnext_data::Record<'_>, dtnext_data::Record<'_>), RuleError> {
    let data = fun_data(package)?
        .table("Act5FunData")
        .ok_or_else(|| RuleError::internal("缺少 Act5FunData"))?;
    let constants = data
        .table("ConstData")
        .ok_or_else(|| RuleError::internal("缺少竞猜常量"))?;
    Ok((data, constants))
}

pub(super) fn bet_unlocked(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
) -> Result<bool, RuleError> {
    let (_, constants) = bet_data(package)?;
    let story = constants
        .str("StoryStageId")
        .ok_or_else(|| RuleError::internal("缺少投资教学关"))?;
    Ok(id == story
        || (constants.str("BetStageId") == Some(id) && stage_state(state, "act5fun", story) >= 3))
}

fn act5(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    report: &Value,
    complete: i64,
    previous: i64,
) -> Result<(Value, i64), RuleError> {
    let (data, constants) = bet_data(package)?;
    let passed = complete >= 2;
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
    let score = match score {
        Some(score) => score,
        None if passed => return Err(RuleError::bad_request("战报缺少最终竞猜金额")),
        None => {
            return Ok((
                json!({"result":1,"score":0,"isHighScore":false,"npcResult":{},
            "playerResult":{"totalWin":0,"streak":0,"totalRound":0},"reward":[]}),
                complete,
            ))
        }
    };
    let wins = results.values().filter(|win| **win).count();
    // 官方日志有 roundIndex；按回合恢复最大连胜。线上 streak 是最大还是末尾连胜尚无抓包。
    let (mut streak, mut max_streak, mut previous_round) = (0, 0, None);
    for (round, win) in &results {
        if previous_round.is_some_and(|last| *round != last + 1) {
            streak = 0;
        }
        streak = if *win { streak + 1 } else { 0 };
        max_streak = max_streak.max(streak);
        previous_round = Some(*round);
    }
    let high = state
        .get_i64(&["aprilFool", "act5fun", "highScore"])
        .unwrap_or(0);
    let is_high = passed && is_bet && score > high;
    if is_high {
        state.set_i64(&["aprilFool", "act5fun", "highScore"], score)?;
    }
    let complete = if passed && is_bet {
        let minimum = constants
            .i64("MinFundDrop")
            .ok_or_else(|| RuleError::internal("缺少竞猜领奖门槛"))?;
        if score >= minimum {
            3
        } else {
            2
        }
    } else {
        complete
    };
    let rewards = if complete == 3 && previous < 3 {
        grant(state, package, now, &stage_rewards(package, stage)?)?
    } else {
        Vec::new()
    };
    Ok((
        json!({"result":0,"score":score,"isHighScore":is_high,"npcResult":npc,
        "playerResult":{"totalWin":wins,"streak":max_streak,"totalRound":results.len()},"reward":rewards}),
        complete,
    ))
}
