//! 2025 ARKnoNIGHTS 可由已知战报字段直接确定的目标。
//!
//! 官方 ActivityTable.Act6FunData.StageAchievementMap 给出目标 ID/描述，
//! StageAdditionMap.FeverCoinNum 给出各关首个收集目标。
//! PRTS《四月辑录》2025 /《愚人节活动/2025》明确评价星独立于通关状态、
//! 可以跨场积累；因此仅在目标本身要求通关时检查战斗结果。
//! https://prts.wiki/w/四月辑录#2025
//! 其余动作目标的日志映射未证实，不以缺失伤害/事件日志推定达成。

use dtnext_data::Package;
use serde_json::{Map, Value};

use super::{dict, entry, fun_data};
use crate::RuleError;

fn count(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|value| (0..=i32::MAX as i64).contains(value))
}

/// SIMPLE 类型的动作日志有固定逗号前缀；仅接受完整键，不做子串匹配。
/// 客户端 Nodes.LogExtraBattleInfoUnsafe.Execute 使用 `{logType},{key}`；
/// 官方 buff_template_data 的 yrjump_log_achievement/act6fun_achievement_11
/// 分别指定 fly_over_char/kill_char，前者在飞越时累加，后者在击倒干员时累加。
fn log_count(extra: Option<&Map<String, Value>>, key: &str) -> Option<i64> {
    let extra = extra?;
    extra
        .get(key)
        .or_else(|| extra.get(&format!("SIMPLE,{key}")))
        .and_then(count)
}

/// 原有战报币数键；缺失与实际采集零个必须区分。
pub(super) fn coin_count(extra: Option<&Map<String, Value>>) -> Option<i64> {
    log_count(extra, "coin_collect_cnt")
}

/// 返回本场有依据达成的目标；调用方仅增补存档键，保留历史成就及其值。
///
/// `pass_sec` 来自本场 `battleData.completeTime`，与响应 `passSec` 同源；
/// 不能拿跨场最佳耗时配合本场币数达成限时收集目标。
pub(super) fn earned(
    package: &Package,
    stage: &str,
    complete: i64,
    pass_sec: i64,
    extra: Option<&Map<String, Value>>,
) -> Result<Vec<String>, RuleError> {
    let data = fun_data(package)?
        .table("Act6FunData")
        .ok_or_else(|| RuleError::internal("缺少 Act6FunData"))?;
    let additions = dict(data, "StageAdditionMap", stage)
        .ok_or_else(|| RuleError::internal("缺少侧视关卡附加定义"))?;
    let targets = entry(data, "StageAchievementMap", stage)
        .and_then(|item| item.list("Value"))
        .ok_or_else(|| RuleError::internal("缺少侧视关卡成就定义"))?;
    let coin = coin_count(extra);
    let passed = (2..=3).contains(&complete);
    let time_valid = pass_sec >= 0;
    let threshold = additions.i64("FeverCoinNum").filter(|value| *value > 0);
    let mut earned = Vec::new();

    for index in 0..targets.len() {
        let Some(target) = targets.table(index) else {
            continue;
        };
        let Some(id) = target.str("AchievementId") else {
            continue;
        };
        // 保留原有准确目标 ID 的显式达成事件，只接受本关表中真实存在的 ID。
        let explicit = log_count(extra, id).is_some_and(|value| value > 0);
        let first_collect = target.i64("SortId") == Some(1)
            && coin.is_some_and(|coin| threshold.is_some_and(|threshold| coin >= threshold));
        let objective = match id {
            // 同场全收集并通关。
            "act6fun_achv_0102" => passed && coin.is_some_and(|coin| coin >= 9),
            // 同场全收集且两分钟内通关，不能混用历史最佳速度。
            "act6fun_achv_0502" => {
                passed && time_valid && pass_sec <= 120 && coin.is_some_and(|coin| coin >= 28)
            }
            // 官方 yrjump_log_achievement 在飞跃干员所在格时累计 fly_over_char。
            "act6fun_achv_0602" => {
                log_count(extra, "fly_over_char").is_some_and(|count| count >= 3)
            }
            // 明确采集日志为 0..6 才满足；缺失日志不能当零币。
            "act6fun_achv_0802" => passed && coin.is_some_and(|coin| coin <= 6),
            // 官方 act6fun_achievement_11 仅在目标为干员且被击倒时累计 kill_char。
            "act6fun_achv_s0102" => {
                passed && log_count(extra, "kill_char").is_some_and(|count| count >= 6)
            }
            // 抵达蓝点意味着本场通关。
            "act6fun_achv_s0202" => passed && time_valid && pass_sec <= 50,
            _ => false,
        };
        if explicit || first_collect || objective {
            earned.push(id.to_owned());
        }
    }
    Ok(earned)
}
