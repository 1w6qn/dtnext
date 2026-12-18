//! 累计勋章的战报增量与跨期目标选择。

use super::*;

pub(crate) struct CounterRule {
    pub target: i64,
    pub correct_target: bool,
    pub partial: bool,
}

impl MedalEvent {
    pub(crate) fn counter_rule(&self, def: &MedalDef, saved_target: Option<i64>) -> Option<CounterRule> {
        let defined_target = cumulative_target(&def.template, &def.params);
        let balloons = def.id == act38side::BALLOONS;
        let ruin = act44side::is_medal(&def.id);
        let snow = act46side::is_medal(&def.id);
        let taichi = def.template == "ActivityHoldTaichi";
        let use_defined_target = def.id == "medal_activity_13d5_02" || balloons || ruin || taichi;
        let target = if use_defined_target {
            defined_target
        } else {
            saved_target.or(defined_target)
        };
        let target = target?;
        Some(CounterRule {
            target,
            correct_target: use_defined_target && saved_target != Some(target),
            partial: self.partial_counters || balloons || ruin || snow || taichi,
        })
    }
}

/// 累计型战斗统计模板：进度 = 存档基线 + 战斗结算累计（跨场累加，不按单场判定）。
///
/// 目标位来自 unlockParam：TotalSimpleTokenCount 取 param[2]，PassStageKilledTotal 取 param[3]。
pub(crate) const CUMULATIVE_BATTLE_TEMPLATES: &[&str] = &[
    "TotalSimpleTokenCount",
    "PassStageKilledTotal",
    "PassStageWithActiveTotal",
    // 活动期间累计族（第一百三十四切片）：按 stage 所属活动窗口记进 dnExt 计数器。
    "ActivityKilledTotal",
    "ActivityBattleHeal",
    "ActivityHoldTaichi",
    "ActivityCutTree",
    "ActivityConfinementTotal",
    "Act25SideSimpleEventAtLeast",
    "ActVecBreakV2SimpleEventAtLeast",
];

/// 累计型模板的目标位（内容包口径；仅在存档没有冻结目标时使用）。
fn cumulative_target(template: &str, param: &[String]) -> Option<i64> {
    let target = match template {
        // [活动 id, 战斗统计键, 目标计数, (排除关卡清单)]
        "TotalSimpleTokenCount" => param_num(param, 2, 0),
        // [通关门槛, 关卡清单, 敌人清单, 目标击杀数]
        "PassStageKilledTotal" => param_num(param, 3, 0),
        // [通关门槛(2), 关卡清单, 装置键, 目标累计数]
        "PassStageWithActiveTotal" => param_num(param, 3, 0),
        // —— 活动累计族（第一百三十四切片）：目标位在参数尾部。 ——
        // [活动, 敌人清单, 目标击杀数]
        "ActivityKilledTotal" => param_num(param, 2, 0),
        // [活动, 目标治疗量]
        "ActivityBattleHeal" | "ActivityHoldTaichi" => param_num(param, 1, 0),
        // [活动, 装置/统计键, 目标累计数]
        "ActivityCutTree" | "ActivityConfinementTotal" | "Act25SideSimpleEventAtLeast" => {
            param_num(param, 2, 0)
        }
        // [活动, 未解析参数位(1/3), 统计键, 目标累计数]
        "ActVecBreakV2SimpleEventAtLeast" => param_num(param, 3, 0),
        _ => 0,
    };
    (target > 0).then_some(target)
}

/// 累计型模板本场的计数增量：返回 (计数器键, 增量)；本场不适用时 None。
///
/// 语义依据内容包 `MedalPerData.GetMethod` 官方文案：TotalSimpleTokenCount 是「活动期间累计
/// 触发某战场统计 N 次」（param[3] 是**排除**的关卡清单，如「不包含教学关」）；PassStageKilledTotal
/// 是「累计击杀清单内敌人 N 个」（param[1] 为计入关卡清单，param[0] 为通关门槛）。
pub(crate) fn cumulative_battle_delta(
    pkg: &Package,
    def: &MedalDef,
    stats: &BattleMedalStats<'_>,
    now: i64,
) -> Option<(String, i64)> {
    let template = def.template.as_str();
    if !CUMULATIVE_BATTLE_TEMPLATES.contains(&template)
        || (stats.complete_state < 2 && template != "TotalSimpleTokenCount")
    {
        return None;
    }
    let param = &def.params;
    let key = counter_key(template, param)?;
    match template {
        "TotalSimpleTokenCount" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let excluded = split_stat_list(param.get(3).map(String::as_str).unwrap_or(""));
            if excluded.iter().any(|id| id == stats.stage_id) {
                return None;
            }
            let stat = param.get(1).map(String::as_str).unwrap_or("");
            if stat.is_empty() {
                return None;
            }
            let delta = if act44side::is_battle_stat(activity, stat) {
                act44side::battle_stat(stats.extra_info, stat)
            } else {
                token_stat_value(stats.extra_info, &[stat.to_string()])
            };
            (delta > 0).then_some((key, delta))
        }
        "PassStageKilledTotal" => {
            if stats.complete_state < param_num(param, 0, 2).max(2) {
                return None;
            }
            if !stage_in_spec(
                param.get(1).map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return None;
            }
            let enemies = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            let delta = if def.id == act38side::BALLOONS {
                act38side::balloon_kills(stats.enemy_stats, &enemies)
            } else {
                enemy_stat_value(stats.enemy_stats, &enemies, "HP_ZERO")
            };
            (delta > 0).then_some((key, delta))
        }
        "PassStageWithActiveTotal" => {
            // param = [通关门槛, 关卡清单, 装置键, 目标累计数]；清单外关卡不计，清单内累加该装置计数。
            if stats.complete_state < param_num(param, 0, 2) {
                return None;
            }
            let list = split_stat_list(param.get(1).map(String::as_str).unwrap_or(""));
            if !list.iter().any(|id| id == stats.stage_id) {
                return None;
            }
            let stat = param.get(2).map(String::as_str).unwrap_or("");
            let delta = battle_info_stat(stats.extra_info, stat);
            (delta > 0).then_some((key, delta))
        }
        // —— 活动累计族（第一百三十四切片）：统一要求 3★、本场关属于该活动、且在活动窗口内。 ——
        "ActivityKilledTotal" => {
            // param = [活动, 敌人清单(;), 目标击杀数]；只计 HP_ZERO（击杀计数类型，见参考实现
            // DoctoratePy/server/mission.py:877 的同一口径），不计 ENCOUNTER 等出场计数。
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let enemies = split_stat_list(param.get(1).map(String::as_str).unwrap_or(""));
            let delta = enemy_stat_value(stats.enemy_stats, &enemies, "HP_ZERO");
            (delta > 0).then_some((key, delta))
        }
        "ActivityBattleHeal" => {
            // param = [活动, 目标治疗量]；战报 stats.totalHeal 是整场总治疗量。
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            (stats.total_heal > 0).then_some((key, stats.total_heal))
        }
        "ActivityHoldTaichi" => {
            if !activity_cumulative_gate(pkg, param.first()?, stats, now) {
                return None;
            }
            let delta = exact_battle_stat(stats.extra_info, "locate_on_tile_yinyang");
            (delta > 0).then_some((key, delta))
        }
        "Act25SideSimpleEventAtLeast" => {
            let activity = param.first().map(String::as_str)?;
            if !crate::act25side::content::stage_belongs(stats.stage_id)
                || activity::act25side::edition_at(pkg, now, false) != Some(activity)
            {
                return None;
            }
            let delta = battle_info_stat(stats.extra_info, param.get(1)?);
            (delta > 0).then_some((key, delta))
        }
        "ActivityCutTree" | "ActivityConfinementTotal" => {
            // param = [活动, 装置/统计键, 目标累计数]；键按复合键子串聚合（同 battle_info_stat）。
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let stat = param.get(1).map(String::as_str).unwrap_or("");
            let delta = battle_info_stat(stats.extra_info, stat);
            (delta > 0).then_some((key, delta))
        }
        "ActVecBreakV2SimpleEventAtLeast" => {
            // param = [活动, 未解析参数位(1/3), 统计键, 目标累计数]；param[1] 含义未明（记 WEAK），
            // 只用活动 + 统计键门控。
            let activity = param.first().map(String::as_str).unwrap_or("");
            if !activity_cumulative_gate(pkg, activity, stats, now) {
                return None;
            }
            let stat = param.get(2).map(String::as_str).unwrap_or("");
            let delta = battle_info_stat(stats.extra_info, stat);
            (delta > 0).then_some((key, delta))
        }
        _ => None,
    }
}
