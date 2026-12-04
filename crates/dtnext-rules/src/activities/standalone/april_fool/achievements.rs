//! 2025 ARKnoNIGHTS 评价星判定。
//!
//! 官方 ActivityTable.Act6FunData.StageAchievementMap 给出目标 ID/描述，
//! StageAdditionMap.FeverCoinNum 给出各关首个收集目标。
//! PRTS《四月辑录》2025 /《愚人节活动/2025》明确评价星独立于通关状态、
//! 可以跨场积累；因此仅在目标本身要求通关时检查战斗结果。
//! https://prts.wiki/w/四月辑录#2025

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
/// 官方 buff_template_holder 中的收集、同格、飞越和击倒目标使用固定日志键。
fn log_count(extra: Option<&Map<String, Value>>, key: &str) -> Option<i64> {
    let extra = extra?;
    extra
        .get(key)
        .or_else(|| extra.get(&format!("SIMPLE,{key}")))
        .and_then(count)
}

pub(super) fn coin_count(stats: &Value) -> Option<i64> {
    let extra = stats.get("extraBattleInfo")?.as_object()?;
    let value = extra
        .get("SIMPLE,coin_collect_cnt")
        .or_else(|| extra.get("coin_collect_cnt"));
    // yrcoin_collect 只在拾取时累加，完整字典中没有该日志即为零枚。
    value.map_or(Some(0), count)
}

fn reached_exit(extra: Option<&Map<String, Value>>, enemies: &[&str], full_hp: bool) -> bool {
    // Act6FunGameMode._LogEnemyReachExit 记录抵达时的血量，精确到三位小数。
    extra.into_iter().flatten().any(|(key, value)| {
        let mut fields = key.split(',');
        let (Some("ATTRIBUTE"), Some(enemy), Some("HP_RATIO"), Some(hp), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return false;
        };
        let valid_hp = if full_hp {
            hp == "1.000"
        } else {
            hp.parse::<f64>().is_ok_and(|hp| (0.0..=1.0).contains(&hp))
        };
        enemies.contains(&enemy) && valid_hp && count(value).is_some_and(|n| n > 0)
    })
}

/// 返回本场有依据达成的目标；调用方仅增补存档键，保留历史成就及其值。
///
/// 限时目标使用本场未取整的毫秒数，保留秒数边界精度。
pub(super) fn earned(
    package: &Package,
    stage: &str,
    complete: i64,
    elapsed_ms: i64,
    stats: &Value,
) -> Result<Vec<String>, RuleError> {
    let data = fun_data(package)?
        .table("Act6FunData")
        .ok_or_else(|| RuleError::internal("缺少 Act6FunData"))?;
    let additions = dict(data, "StageAdditionMap", stage)
        .ok_or_else(|| RuleError::internal("缺少侧视关卡附加定义"))?;
    let targets = entry(data, "StageAchievementMap", stage)
        .and_then(|item| item.list("Value"))
        .ok_or_else(|| RuleError::internal("缺少侧视关卡成就定义"))?;
    let extra = stats.get("extraBattleInfo").and_then(Value::as_object);
    let coin = coin_count(stats);
    let passed = (2..=3).contains(&complete);
    let threshold = additions.i64("FeverCoinNum").filter(|value| *value > 0);
    let mut earned = Vec::new();

    for index in 0..targets.len() {
        let Some(target) = targets.table(index) else {
            continue;
        };
        let Some(id) = target.str("AchievementId") else {
            continue;
        };
        let first_collect = target.i64("SortId") == Some(1)
            && coin.is_some_and(|coin| threshold.is_some_and(|threshold| coin >= threshold));
        let objective = match id {
            // 同场全收集并通关。
            "act6fun_achv_0102" => passed && coin.is_some_and(|coin| coin >= 9),
            // 官方 act6fun_achievement_04 在同格计时完成时记录 stay_with_char。
            "act6fun_achv_0202" => {
                log_count(extra, "stay_with_char").is_some_and(|count| count > 0)
            }
            "act6fun_achv_0302" => {
                // AK-3 出场的三种友军，排除玩家操控的萨卡兹穿刺手和收集物。
                passed
                    && reached_exit(
                        extra,
                        &[
                            "enemy_1071_dftman",
                            "enemy_1010_demon",
                            "enemy_1072_dlancer",
                        ],
                        false,
                    )
            }
            "act6fun_achv_0402" => passed && reached_exit(extra, &["enemy_1533_stmkgt"], false),
            // 官方 yrtikt_collect_log 只在解救友好生物后写入。
            "act6fun_achv_0403" | "act6fun_achv_0703" => {
                log_count(extra, "ticket_collected").is_some_and(|count| count > 0)
            }
            // 同场全收集且两分钟内通关，不能混用历史最佳速度。
            "act6fun_achv_0502" => {
                passed && elapsed_ms <= 120_000 && coin.is_some_and(|coin| coin >= 28)
            }
            // 官方 yrjump_log_achievement 在飞跃干员所在格时累计 fly_over_char。
            "act6fun_achv_0602" => {
                log_count(extra, "fly_over_char").is_some_and(|count| count >= 3)
            }
            // AK-7 的玩家操控单位没有生命恢复，抵达记录须为满血。
            "act6fun_achv_0702" => passed && reached_exit(extra, &["enemy_5061_yrpeop"], true),
            "act6fun_achv_0802" => passed && coin.is_some_and(|coin| coin <= 6),
            // 官方 act6fun_achievement_11 仅在目标为干员且被击倒时累计 kill_char。
            "act6fun_achv_s0102" => {
                passed && log_count(extra, "kill_char").is_some_and(|count| count >= 6)
            }
            // 抵达蓝点意味着本场通关。
            "act6fun_achv_s0202" => passed && elapsed_ms <= 50_000,
            _ => false,
        };
        if first_collect || objective {
            earned.push(id.to_owned());
        }
    }
    Ok(earned)
}
