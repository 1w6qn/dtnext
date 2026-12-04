//! 战报统计的单场与累计勋章结算及 WAL 恢复。

use std::collections::{HashMap, HashSet};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

use super::{
    ACTIVITY_BASIC_INFO, ACTIVITY_TABLE, MedalDef, act38side,
    act44side, act46side, additive_baselines, bump_counter,
    counter_key, counter_value, ensure_medal_entry, entry_done,
    freeze_baselines, in_activity_window, load_stages, mark_pending_finished,
    medal_defs, param_num, saved_progress, saved_target,
    settle_collection_medals, split_stat_list, stage_activity, stage_activity_id,
};

/// 原活动和复刻共享同一勋章套组，但不能把同名统计的其它活动误当成本活动。
fn same_medal_activity(left: dtnext_data::Record<'_>, right: dtnext_data::Record<'_>) -> bool {
    if left.str("Id").is_some_and(|id| right.str("Id") == Some(id)) {
        return true;
    }
    left.str("MedalGroupId")
        .filter(|group| !group.is_empty())
        .is_some_and(|group| right.str("MedalGroupId") == Some(group))
}

/// 勋章在原活动或共享套组的复刻开放时推进；常驻关卡重打不构成新的活动窗口。
fn medal_activity_open(pkg: &Package, activity: dtnext_data::Record<'_>, now: i64) -> bool {
    let window = |record: dtnext_data::Record<'_>| {
        in_activity_window(
            (
                record.i64("StartTime").unwrap_or(0),
                record.i64("EndTime").unwrap_or(0),
            ),
            now,
        )
    };
    if window(activity) {
        return true;
    }
    if activity
        .str("MedalGroupId")
        .filter(|group| !group.is_empty())
        .is_none()
    {
        return false;
    }
    pkg.keys(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO)
        .unwrap_or_default()
        .iter()
        .filter_map(|id| pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id))
        .any(|other| same_medal_activity(activity, other) && window(other))
}

fn stage_belongs_to_activity(pkg: &Package, stage_id: &str, activity_id: &str) -> bool {
    let Some(activity) = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id) else {
        return false;
    };
    if let Some(owner) = stage_activity(pkg, stage_id) {
        return same_medal_activity(owner, activity);
    }
    false
}

/// 活动累计默认要求通关。逐影集趣提交的败局也计入吹散云团奖章。
fn activity_cumulative_gate(
    pkg: &Package,
    activity: &str,
    stats: &BattleMedalStats<'_>,
    now: i64,
) -> bool {
    let count_defeat = stats.complete_state == 1 && crate::act_dp::is_activity(pkg, activity);
    if activity.is_empty() || (stats.complete_state < 2 && !count_defeat) {
        return false;
    }
    if matches!(activity, crate::act44side::ORIGINAL | crate::act44side::RERUN) {
        return crate::act44side::stage_belongs(stats.stage_id)
            && crate::act44side::edition_at(pkg, now, false) == Some(activity);
    }
    if matches!(activity, crate::act46side::ORIGINAL | crate::act46side::RERUN) {
        return crate::act46side::stage_belongs(stats.stage_id)
            && crate::act46side::edition_at(pkg, now, false) == Some(activity);
    }
    if crate::act9d0::is_activity(pkg, activity) && !crate::act9d0::custom_edition(activity) {
        return crate::act9d0::edition_for_stage(pkg, stats.stage_id, now) == Some(activity);
    }
    if !stage_belongs_to_activity(pkg, stats.stage_id, activity) {
        return false;
    }
    pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity)
        .map(|record| medal_activity_open(pkg, record, now))
        .unwrap_or(false)
}

/// 单场战斗统计模板：条件在本场满足即点亮（达成型，不累计场次）。
const BATTLE_MEDAL_TEMPLATES: &[&str] = &[
    "PassStageKilled",
    "PassStageKilledLess",
    "PassStageWithSimpleCountMore",
    "PassStageWithSimpleCountLess",
    "PassStageWithSimpleTokenCountMore",
    "PassStageWithSimpleTokenCountLess",
    "PassStageWithSimpleTokenCountMax",
    // 单场战斗统计族（pass-stats，第 120 切片扩展）：11 个达成型模板。
    "PassStageWithBossRush",
    "PassStageWithTrapSurvived",
    "PassStageWithTrapSurvivedLess",
    "PassStageWithCutTree",
    "PassStageWithActiveLess",
    "PassStageWithAtLeast",
    "PassStageWithTechTree",
    "PassStageWithTower",
    "PassStageWithDetailDiffCountMore",
    "PassStageWithLessDeploy",
    "PassStageWithEnemyActiveLess",
    "PassStageWithKillSurvive",
    "PassStageWithDeadInLess",
    "PassStageWithoutBossShield",
    "PassStageWithReedResidue",
    // 单场战报统计（非 PassStage 前缀）：通关任一活动关卡时该统计累计 >= N（getMethod
    // 「通关任一活动关卡时总计改变变奏至少3次」；官服档 medal_activity_29side_07 val=[]）。
    "SimpleTokenCountMoreInManyStages",
    // 活动单场统计（第九十三/一百三十四切片）：活动期间单场达成即点亮。
    "ActivityPassStageWithSimpleTokenCountMore",
    // 矢量突破 V2 单场（活动关池）：通关指定关并按单场统计/敌人计数判定。
    "ActVecBreakV2LevelSimpleEventAtLeast",
    "ActVecBreakV2PassStageWithEnemyKilled",
    "ActVecBreakV2PassStageWithSkillUsed",
];

/// 累计型战斗统计模板：进度 = 存档基线 + 战斗结算累计（跨场累加，不按单场判定）。
///
/// 目标位来自 unlockParam：TotalSimpleTokenCount 取 param[2]，PassStageKilledTotal 取 param[3]。
const CUMULATIVE_BATTLE_TEMPLATES: &[&str] = &[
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

/// 一场战斗的统计载荷（解密战报 battleData.stats 的两路计数）。
pub struct BattleMedalStats<'a> {
    /// 本场关卡 id（战报结算的关卡）。
    pub stage_id: &'a str,
    /// 战报 completeState（3 = 三星通关）。
    pub complete_state: i64,
    /// stats.enemyStats：行形如 {"Key":{"enemyId":..,"counterType":..},"Value":N}。
    pub enemy_stats: &'a Value,
    /// stats.charStats：尚未激活的动力装甲由单位死亡计数记录。
    pub char_stats: &'a Value,
    /// stats.extraBattleInfo：统计名到计数的对象 map。
    pub extra_info: &'a Value,
    /// stats.totalHeal：本场总治疗量（ActivityBattleHeal 累计用）。
    pub total_heal: i64,
    pub deepsea_tech: Option<&'a [String]>,
}

/// JSON 数值读数（数字/数字字符串；布尔 true 记 1；其它记 0）。
pub(crate) fn stat_number(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(number)) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value as i64))
            .unwrap_or(0),
        Some(Value::String(text)) => text.trim().parse::<i64>().unwrap_or(0),
        Some(Value::Bool(true)) => 1,
        _ => 0,
    }
}

fn exact_battle_stat(stats: &Value, event: &str) -> i64 {
    stats.as_object().into_iter().flat_map(|rows| rows.iter())
        .filter(|(key, _)| key.split(',').any(|field| field == event))
        .map(|(_, value)| stat_number(Some(value)).max(0))
        .fold(0, i64::saturating_add)
}

/// enemyStats 里指定敌人（可分号多个，空 = 全部）与计数器类型的计数之和。
fn enemy_stat_value(enemy_stats: &Value, enemy_ids: &[String], counter_type: &str) -> i64 {
    let Some(rows) = enemy_stats.as_array() else {
        return 0;
    };
    let mut sum = 0;
    for row in rows {
        let key = row.get("Key");
        let enemy_id = key
            .and_then(|key| key.get("enemyId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !enemy_ids.is_empty() && !enemy_ids.iter().any(|want| want == enemy_id) {
            continue;
        }
        if !counter_type.is_empty() {
            let counter = key
                .and_then(|key| key.get("counterType"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if counter != counter_type {
                continue;
            }
        }
        sum += stat_number(row.get("Value")).max(0);
    }
    sum
}

/// extraBattleInfo 里指定统计名（可分号多个）的计数之和；兼容裸键与战报复合键。
fn token_stat_value(extra_info: &Value, stat_names: &[String]) -> i64 {
    let Some(map) = extra_info.as_object() else {
        return 0;
    };
    let mut sum = 0i64;
    for (name, value) in map {
        // 同一战报行即使命中多个参数也只计一次，避免重叠统计名导致双计。
        if !stat_names
            .iter()
            .any(|stat| !stat.is_empty() && name.contains(stat))
        {
            continue;
        }
        let count = match value {
            Value::Null | Value::Bool(false) => 0,
            Value::Number(number) => number
                .as_i64()
                .or_else(|| number.as_f64().map(|value| value as i64))
                .unwrap_or(0)
                .max(0),
            Value::String(text) => text
                .trim()
                .parse::<i64>()
                .map(|value| value.max(0))
                .unwrap_or(1),
            _ => 1,
        };
        sum = sum.saturating_add(count);
    }
    sum
}

/// extraBattleInfo 里键名包含指定片段的计数之和（战报键是复合键，参数给的是裸 id）。
///
/// 【读码/实测样本】客户端战报 `battleData.stats.extraBattleInfo` 的键是「统计类型,参数」
/// 复合键（实测样本 `KILL_COUNT,char_4123_ela`，见 D:/develop/DoctorateTs/data/battledata.json:169），
/// 而勋章 UnlockParam 里给的是裸装置/统计 id（如 `trap_025_prison`、`dsshell_overlapped`）。
/// 参考实现 DoctoratePy 对同一字段用「参数是键的子串」聚合（server/mission.py:380-399 的 `args in k`），
/// 本引擎沿用该口径：命中所有键名包含 needle 的条目并求和（缺键 = 0）。
fn battle_info_stat(extra_info: &Value, needle: &str) -> i64 {
    let Some(map) = extra_info.as_object() else {
        return 0;
    };
    let needle = needle.trim();
    if needle.is_empty() {
        return 0;
    }
    map.iter()
        .filter(|(name, _)| name.contains(needle))
        .map(|(_, value)| stat_number(Some(value)).max(0))
        .sum()
}

/// enemyStats 里 (敌人 id, 计数类型) 都命中的第一行计数值；缺行 = 0。
fn enemy_stat_row(enemy_stats: &Value, enemy_id: &str, counter_type: &str) -> i64 {
    let Some(rows) = enemy_stats.as_array() else {
        return 0;
    };
    for row in rows {
        let key = row.get("Key");
        let id = key
            .and_then(|key| key.get("enemyId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let counter = key
            .and_then(|key| key.get("counterType"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if id == enemy_id && counter == counter_type {
            return stat_number(row.get("Value")).max(0);
        }
    }
    0
}

/// enemyStats 里是否出现过指定敌人 id（忽略计数类型；KillSurvive 用）。
fn enemy_stat_hit(enemy_stats: &Value, enemy_id: &str) -> bool {
    let Some(rows) = enemy_stats.as_array() else {
        return false;
    };
    rows.iter().any(|row| {
        row.get("Key")
            .and_then(|key| key.get("enemyId"))
            .and_then(Value::as_str)
            == Some(enemy_id)
    })
}

/// 达成型模板是否要补写 `val=[[1,1]]`。
///
/// 【实测】官服真实存档里本族 26 枚已达成样本：21 枚 `val=[[1,1]]`，5 枚 `val=[]`
/// （LessDeploy ×3、DetailDiffCountMore ×1、WithoutBossShield ×1）；旧 7 个模板在存档里全部是 `[]`。
/// 因此只对观测到 `[[1,1]]` 的模板补写目标位，LessDeploy/DetailDiffCountMore 保持空 val。
fn battle_template_writes_val(template: &str) -> bool {
    matches!(
        template,
        "PassStageWithBossRush"
            | "PassStageWithTrapSurvived"
            | "PassStageWithTrapSurvivedLess"
            | "PassStageWithCutTree"
            | "PassStageWithActiveLess"
            | "PassStageWithAtLeast"
            | "PassStageWithTechTree"
            | "PassStageWithTower"
            | "PassStageWithEnemyActiveLess"
            | "PassStageWithKillSurvive"
            // 活动单场族（第一百三十四切片）：实测样本 35side_06/35side_07 达标后 val=[[1,1]]。
            | "ActivityPassStageWithSimpleTokenCountMore"
            | "ActVecBreakV2LevelSimpleEventAtLeast"
            | "ActVecBreakV2PassStageWithEnemyKilled"
            | "ActVecBreakV2PassStageWithSkillUsed"
    )
}

/// 参数里的关卡清单（分号分隔）是否包含本场关卡；清单为空视为不限关卡。
fn stage_in_spec(spec: &str, stage_id: &str) -> bool {
    let list = split_stat_list(spec);
    list.is_empty() || list.iter().any(|want| want == stage_id)
}

/// 活动单场族（4 个模板）的判定：参数位与通用单场族不同，param[0] 是活动 id。
///
/// 【参数布局】（medal_table.medalList[].unlockParam，第一百三十四切片实测）
/// - ActivityPassStageWithSimpleTokenCountMore：[活动, 通关门槛, 关卡, 统计键, 至少数]
/// - ActVecBreakV2LevelSimpleEventAtLeast：[活动, 通关门槛, 关卡, 统计键, 至少数]
/// - ActVecBreakV2PassStageWithEnemyKilled：[关卡, 敌人 id, 计数类型, 至少数]
/// - ActVecBreakV2PassStageWithSkillUsed：[关卡, 统计键, 至少数]
///
/// 通关门槛统一叠加 completeState >= 2 下限；所属活动与开放窗口由 record_battle_stats 门控。
fn activity_flag_done(template: &str, param: &[String], stats: &BattleMedalStats<'_>) -> bool {
    match template {
        "ActivityPassStageWithSimpleTokenCountMore" | "ActVecBreakV2LevelSimpleEventAtLeast" => {
            let gate = param_num(param, 1, 3).max(2);
            if stats.complete_state < gate {
                return false;
            }
            if !stage_in_spec(
                param.get(2).map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return false;
            }
            let key = param.get(3).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 4, 1).max(1)
        }
        "ActVecBreakV2PassStageWithEnemyKilled" => {
            if stats.complete_state < 2 {
                return false;
            }
            if !stage_in_spec(
                param.first().map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return false;
            }
            let enemy = param.get(1).map(String::as_str).unwrap_or("");
            let counter = param.get(2).map(String::as_str).unwrap_or("");
            enemy_stat_row(stats.enemy_stats, enemy, counter) >= param_num(param, 3, 1).max(1)
        }
        "ActVecBreakV2PassStageWithSkillUsed" => {
            if stats.complete_state < 2 {
                return false;
            }
            if !stage_in_spec(
                param.first().map(String::as_str).unwrap_or(""),
                stats.stage_id,
            ) {
                return false;
            }
            let key = param.get(1).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 2, 1).max(1)
        }
        _ => false,
    }
}

/// 单个模板的判定：通关门槛（param[0]）+ 关卡（param[1]）+ 本场统计条件。
fn battle_template_done(def: &MedalDef, stats: &BattleMedalStats<'_>) -> bool {
    let template = def.template.as_str();
    let param = &def.params;
    // 缺失统计与真实的「零次」不同：否则不完整战报会免费满足 <=0 / 零部署等条件，
    // 连带错误点亮镀层。空数组/空对象仍表示本场已上报、且没有对应事件。
    let volcano_bottle = stats.stage_id == "act27side_mo01"
        && template == "PassStageWithSimpleCountMore"
        && param.get(2).is_some_and(|enemy| enemy == "trap_123_stmbot")
        && param.get(3).is_some_and(|counter| counter == "be_killed");
    let firework_show = def.id == act38side::FIREWORK_SHOW;
    let needs_enemy_stats = !volcano_bottle && !firework_show && matches!(
        template,
        "PassStageKilled"
            | "PassStageKilledLess"
            | "PassStageWithSimpleCountMore"
            | "PassStageWithSimpleCountLess"
            | "PassStageWithEnemyActiveLess"
            | "PassStageWithKillSurvive"
            | "ActVecBreakV2PassStageWithEnemyKilled"
    );
    if needs_enemy_stats {
        if !stats.enemy_stats.is_array() {
            return false;
        }
    } else if template != "PassStageWithBossRush" && !stats.extra_info.is_object() {
        return false;
    }
    // 活动单场族参数位不同（param[0] 是活动 id 而不是通关门槛），先分流。
    if matches!(
        template,
        "ActivityPassStageWithSimpleTokenCountMore"
            | "ActVecBreakV2LevelSimpleEventAtLeast"
            | "ActVecBreakV2PassStageWithEnemyKilled"
            | "ActVecBreakV2PassStageWithSkillUsed"
    ) {
        return activity_flag_done(template, param, stats);
    }
    let gate = param_num(param, 0, 2);
    if stats.complete_state < gate.max(2) {
        return false;
    }
    let stage = param.get(1).map(String::as_str).unwrap_or("");
    if !stage_in_spec(stage, stats.stage_id) {
        return false;
    }
    match template {
        "PassStageWithReedResidue" => {
            let expected = match stats.stage_id {
                "act22side_06" => 29i64,
                "act22side_ex08" => 33,
                _ => return false,
            };
            // LogExtraBattleInfoForTile 按终场模式计数。ReedTile 的燃烧模式为 1。
            let extinguished = stat_number(stats.extra_info.get("SIMPLE,tile_reed_mode,0"));
            let burning = stat_number(stats.extra_info.get("SIMPLE,tile_reed_mode,1"));
            let cooldown = stat_number(stats.extra_info.get("SIMPLE,tile_reed_mode,2"));
            let safe = extinguished.saturating_add(cooldown);
            [extinguished, burning, cooldown].iter().all(|n| (0..=expected).contains(n))
                && safe.saturating_add(burning) == expected
                && safe >= param_num(param, 2, expected)
        }
        "PassStageWithDeadInLess" => {
            stats.enemy_stats.as_array().is_some_and(|rows| !rows.is_empty())
                && exact_battle_stat(stats.extra_info, "empgrd_instant_kill") <= param_num(param, 2, -1)
        }
        "PassStageWithoutBossShield" => {
            stats.enemy_stats.as_array().is_some_and(|rows| !rows.is_empty())
                && exact_battle_stat(stats.extra_info, "shield_broken") == 0
        }
        "PassStageKilled" | "PassStageKilledLess" => {
            let enemies = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            // ENCOUNTER 是出场、不是击败；同一敌人有多种统计行，混加会误授章。
            let value = enemy_stat_value(stats.enemy_stats, &enemies, "HP_ZERO");
            if template.ends_with("Less") {
                value <= param_num(param, 3, 0).max(0)
            } else {
                value >= param_num(param, 3, 1).max(1)
            }
        }
        "PassStageWithSimpleCountMore" | "PassStageWithSimpleCountLess" => {
            let enemies = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            let counter = param.get(3).map(|text| text.trim()).unwrap_or("");
            let value = if firework_show {
                let animal = param.get(2).map(String::as_str).unwrap_or("");
                // Act38SideBattleManager.LOG_CARNIVAL 上报 SIMPLE,<装药 id>,carnival。
                crate::mission::activity_battle_event_count(
                    stats.extra_info, stats.enemy_stats, animal, counter,
                )
            } else if volcano_bottle {
                crate::mission::activity_battle_event_count(
                    stats.extra_info, stats.enemy_stats, "trap_123_stmbot", "be_killed",
                )
            } else {
                enemy_stat_value(stats.enemy_stats, &enemies, counter)
            };
            if template.ends_with("Less") {
                value <= param_num(param, 4, 0).max(0)
            } else {
                value >= param_num(param, 4, 1).max(1)
            }
        }
        "PassStageWithSimpleTokenCountMore" | "PassStageWithSimpleTokenCountLess" => {
            let names = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            let value = token_stat_value(stats.extra_info, &names);
            if template.ends_with("Less") {
                value <= param_num(param, 3, 0).max(0)
            } else {
                value >= param_num(param, 3, 1).max(1)
            }
        }
        "PassStageWithSimpleTokenCountMax" => {
            let names = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            token_stat_value(stats.extra_info, &names) >= param_num(param, 3, 1).max(1)
        }
        // —— 单场战斗统计族（pass-stats）：全部已在前置校验里过了「3★ + 目标关卡」。 ——
        "PassStageWithBossRush" => {
            // param = [通关门槛(2), 首领关, 目标数]；门槛与关卡已校验，目标数恒 1。
            true
        }
        "PassStageWithTrapSurvived" => {
            // param = [门槛, 关卡, 装置键, 至少存活数]。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 3, 1).max(1)
        }
        "PassStageWithTrapSurvivedLess" => {
            // param = [门槛, 关卡, 装置键, 存活上限]（缺键记 0）。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) <= param_num(param, 3, 0).max(0)
        }
        "PassStageWithCutTree" => {
            // param = [门槛, 关卡, 装置键, 方向(1=至少/0=至多), 阈值]。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            let value = battle_info_stat(stats.extra_info, key);
            let limit = param_num(param, 4, 0);
            if param.get(3).map(|text| text.trim()).unwrap_or("1") == "1" {
                value >= limit
            } else {
                value <= limit
            }
        }
        "PassStageWithActiveLess" => {
            // param = [门槛, 关卡, 装置键, 计数上限]。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) <= param_num(param, 3, 0).max(0)
        }
        "PassStageWithAtLeast" => {
            // 注意参数位与同族相反：param = [门槛, 关卡, 至少数, 装置/统计键]。
            let key = param.get(3).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 2, 1).max(1)
        }
        "PassStageWithTechTree" => {
            let keys = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            stats.deepsea_tech.is_some_and(|tech| {
                let equipped = keys.iter().filter(|key| tech.contains(key)).count() as i64;
                equipped <= param_num(param, 3, -1)
            })
        }
        "PassStageWithTower" => {
            // param = [门槛, 关卡, 装置键, 至少数]。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            let need = param_num(param, 3, 1).max(1);
            if crate::act11d0::stage_belongs(stats.stage_id) {
                crate::act11d0::tower_captures(stats.extra_info, key).is_some_and(|towers| {
                    towers.values().filter(|capture| capture.held_by_ally()).count() as i64 >= need
                })
            } else {
                battle_info_stat(stats.extra_info, key) >= need
            }
        }
        "PassStageWithDetailDiffCountMore" => {
            // param = [门槛, 关卡, 装置键, 统计键, 至少数]。
            let key = param.get(3).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 4, 1).max(1)
        }
        "PassStageWithLessDeploy" => {
            // param = [门槛, 关卡, 装置键, 部署上限]；语义为严格小于（实测官服样本 limit=8/4/1）。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) < param_num(param, 3, 0)
        }
        "PassStageWithEnemyActiveLess" => {
            // param = [门槛, 关卡, 敌人 id, 计数类型, 上限]；同一 (敌人,计数类型) 行的值 <= 上限（缺行 = 0）。
            let enemy = param.get(2).map(String::as_str).unwrap_or("");
            let counter = param.get(3).map(String::as_str).unwrap_or("");
            enemy_stat_row(stats.enemy_stats, enemy, counter) <= param_num(param, 4, 0).max(0)
        }
        "PassStageWithKillSurvive" => {
            // param = [门槛, 关卡, 敌人 id, (参考忽略的计数类型)]；enemyStats 出现过该敌人即达成。
            enemy_stat_hit(
                stats.enemy_stats,
                param.get(2).map(String::as_str).unwrap_or(""),
            )
        }
        "SimpleTokenCountMoreInManyStages" => {
            // param = [通关门槛, 关卡清单, 战报统计键, 至少次数]；单场战报里该统计累计 >= 阈值。
            // 战报键是复合键（如 `audio_type_changed,...`），按「键名含统计名」聚合（同 battle_info_stat）。
            let key = param.get(2).map(String::as_str).unwrap_or("");
            battle_info_stat(stats.extra_info, key) >= param_num(param, 3, 1).max(1)
        }
        _ => false,
    }
}

fn act19side_battle_medal_done(def: &MedalDef, stats: &BattleMedalStats<'_>) -> bool {
    let param = &def.params;
    if stats.complete_state < param_num(param, 0, 3)
        || !param.get(1).is_some_and(|stage| stage == stats.stage_id)
    {
        return false;
    }
    let event_count = |unit: &str, event: &str| {
        crate::mission::activity_battle_event_count(stats.extra_info, stats.enemy_stats, unit, event)
    };
    match def.template.as_str() {
        "PassStageKilled" => {
            let Some(ids) = param.get(2).and_then(|units| units.split_once(';')) else {
                return false;
            };
            let count = crate::act19side::hidden::armor_defeated(
                stats.enemy_stats,
                stats.extra_info,
                stats.char_stats,
                ids,
            );
            count >= param_num(param, 3, 1).max(1)
        }
        "PassStageKilledLess" => {
            param.get(2).is_some_and(|unit| {
                crate::act19side::hidden::enemy_encountered(stats.enemy_stats, unit)
                    && event_count(unit, "killed") <= param_num(param, 3, 0).max(0)
            })
        }
        "PassStageWithSimpleCountMore" => {
            let Some((unit, event)) = param.get(2).zip(param.get(3)) else {
                return false;
            };
            event_count(unit, event) >= param_num(param, 4, 1).max(1)
        }
        "PassStageWithSimpleTokenCountLess" => {
            let Some((events, token)) = stats.extra_info.as_object().zip(param.get(2)) else {
                return false;
            };
            let count = events
                .iter()
                .filter(|(key, _)| key.rsplit(',').next() == Some(token.as_str()))
                .map(|(_, value)| stat_number(Some(value)).max(0))
                .fold(0, i64::saturating_add);
            count <= param_num(param, 3, 0).max(0)
        }
        _ => false,
    }
}

/// 一场战斗的勋章结算结果：新达成的勋章 id + 累计计数增量。
///
/// 两者都要写进 WAL：重放时用 id 补 fts，用计数器增量复现累计进度。
#[derive(Debug, Default)]
pub struct BattleMedalOutcome {
    /// 本场新达成的勋章 id（单场达成型 + 累计型跨过目标）。
    pub achieved: Vec<String>,
    /// 累计计数增量：(counter_key, delta)，同一计数器键只记一次。
    pub counters: Vec<(String, i64)>,
    /// 累计型勋章达成时的 (medal_id, progress, target)：重放恢复被冻结的 val（崩溃丢失帧）。
    pub vals: Vec<(String, i64, i64)>,
}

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
fn cumulative_battle_delta(
    pkg: &Package,
    def: &MedalDef,
    stats: &BattleMedalStats<'_>,
    now: i64,
) -> Option<(String, i64)> {
    let template = def.template.as_str();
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
                || crate::act25side::content::edition_at(pkg, now, false) != Some(activity)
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

/// 战斗结算后按战报统计结算勋章，返回本场新达成的 id 与累计计数增量。
///
/// 单场统计族（达成型）在本场满足条件即点亮；累计族（TotalSimpleTokenCount /
/// PassStageKilledTotal）先把本场增量记账进 `dnExt.medal.counters.<key>`，再按「存档基线 +
/// 计数器」判是否跨过目标（目标位优先沿用存档冻结值）。已达成的章直接跳过，因此重复结算/
/// 旧存档不会回退。调用方负责把返回值写进 WAL（重放补 fts 与计数器）。
pub fn record_battle_stats(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    started_at: i64,
    stats: &BattleMedalStats<'_>,
) -> Result<BattleMedalOutcome, RuleError> {
    let mut out = BattleMedalOutcome::default();
    let act_dp = crate::act_dp::stage_belongs(pkg, stats.stage_id);
    if stats.complete_state < 2 && !(act_dp && stats.complete_state == 1) {
        return Ok(out);
    }
    let lone_trail = crate::act25side::content::stage_belongs(stats.stage_id);
    let tuning = crate::act29side::stage_belongs(stats.stage_id);
    let terra = crate::act36side::is_stage(stats.stage_id);
    let firework = crate::act38side::stage_belongs(stats.stage_id);
    let gunsmith = crate::act42side::stage_belongs(stats.stage_id);
    let act54side = crate::act54side::stage_belongs(stats.stage_id);
    let act55side = crate::act55side::stage_belongs(stats.stage_id);
    let act19side = crate::act19side::stage_belongs(stats.stage_id);
    let act53side = crate::arkodc::standard_stage(stats.stage_id);
    let ruin = crate::act44side::stage_belongs(stats.stage_id);
    let snow = crate::act46side::stage_belongs(stats.stage_id);
    let collab_sequel = stage_activity_id(stats.stage_id) == Some(crate::act24side::COLLAB_SEQUEL);
    let vec_break = crate::vec_break::stage_belongs(pkg, stats.stage_id);
    let boss_rush = crate::boss_rush::stage_belongs(pkg, stats.stage_id);
    let football = crate::football::stage_belongs(pkg, stats.stage_id);
    let act9d0 = crate::act9d0::uses_shared_stages(pkg, stats.stage_id);
    let battle_time = if act9d0 || act19side || lone_trail || tuning || terra || firework || gunsmith || ruin || snow || collab_sequel || act53side || act54side || act55side || vec_break || boss_rush || act_dp || football {
        started_at
    } else {
        now
    };
    let activity_open = if act9d0 {
        Some(crate::act9d0::edition_for_stage(pkg, stats.stage_id, battle_time).is_some())
    } else if lone_trail {
        Some(crate::act25side::content::edition_at(pkg, battle_time, false).is_some())
    } else if act19side {
        Some(crate::act19side::edition_at(pkg, battle_time, false).is_some())
    } else if gunsmith {
        Some(crate::act42side::content::edition_at(pkg, battle_time, false).is_some())
    } else if firework {
        Some(crate::act38side::edition_at(pkg, battle_time, false).is_some())
    } else if ruin {
        Some(crate::act44side::edition_at(pkg, battle_time, false).is_some())
    } else if snow {
        Some(crate::act46side::edition_at(pkg, battle_time, false).is_some())
    } else if act54side {
        Some(crate::act54side::stage_open(pkg, stats.stage_id, battle_time))
    } else if act53side {
        Some(crate::arkodc::stage_open(pkg, stats.stage_id, battle_time))
    } else if act55side {
        Some(crate::act55side::stage_open(pkg, stats.stage_id, battle_time))
    } else if crate::act24side::is_stage(stats.stage_id) {
        crate::act24side::stage_open(pkg, stats.stage_id, battle_time)
    } else if crate::act12side::is_stage(stats.stage_id) {
        Some(crate::act12side::active_id(pkg, now).is_some())
    } else if tuning {
        Some(crate::act29side::active_id(pkg, battle_time).is_some())
    } else {
        stage_activity(pkg, stats.stage_id).map(|activity| medal_activity_open(pkg, activity, battle_time))
    };
    if activity_open == Some(false) {
        return Ok(out);
    }
    let defs = medal_defs(pkg, battle_time);
    for def in defs.iter() {
        if stats.complete_state < 2 || !BATTLE_MEDAL_TEMPLATES.contains(&def.template.as_str()) {
            continue;
        }
        if entry_done(state, &def.id) {
            continue;
        }
        if def.id == "medal_activity_12side_105" && !stats.extra_info.is_object() {
            continue;
        }
        if matches!(
            def.template.as_str(),
            "ActivityPassStageWithSimpleTokenCountMore" | "ActVecBreakV2LevelSimpleEventAtLeast"
        ) && !activity_cumulative_gate(
            pkg,
            def.params.first().map(String::as_str).unwrap_or(""),
            stats,
            if act9d0 { battle_time } else { now },
        ) {
            continue;
        }
        let done = if def.id.starts_with("medal_activity_19side_") {
            act19side_battle_medal_done(def, stats)
        } else {
            battle_template_done(def, stats)
        };
        if !done {
            continue;
        }
        ensure_medal_entry(state, &def.id)?;
        // 官服样本里多数模板达成时冻结 `val=[[1,1]]`（见 battle_template_writes_val）。
        if battle_template_writes_val(&def.template) || def.id == "medal_activity_19side_08" {
            state.set_value(
                &["medal", "medals", def.id.as_str(), "val"],
                json!([[1, 1]]),
            )?;
        }
        state.set_i64(&["medal", "medals", def.id.as_str(), "fts"], now)?;
        out.achieved.push(def.id.clone());
    }
    // 活动关卡章（PassStageSome）：官方只在活动期间按「通关事件」累加进度——存档里
    // `dungeon.stages` 是历史累计状态，转常驻后的重打不再推进勋章（官服档里
    // 13 枚活动章 val 冻结在部分进度、fts=-1，而对应关卡早已全部 state=3）。
    // 因此这里只在本场关卡命中清单且处于活动窗口时，把「清单内已达标关卡数」写回进度；
    // refresh_medals 的回算路径对这类章直接跳过（见 evaluate 的 PassStageSome 分支）。
    let stage_medals: Vec<&MedalDef> = defs
        .iter()
        .filter(|def| stats.complete_state >= 2 && def.template == "PassStageSome")
        .collect();
    if !stage_medals.is_empty() {
        // 关卡状态快照按需加载：绝大多数战斗没有命中任何活动关卡章，避免每场都扫 1922 关。
        let mut stages: Option<HashMap<String, i64>> = None;
        for def in stage_medals {
            if entry_done(state, &def.id) {
                continue;
            }
            let need = param_num(&def.params, 0, 1);
            if stats.complete_state < need {
                continue;
            }
            let spec = def.params.get(1).map(String::as_str).unwrap_or("");
            if !stage_in_spec(spec, stats.stage_id) {
                continue;
            }
            if activity_open != Some(true) {
                continue;
            }
            let wanted = split_stat_list(spec);
            let target = match param_num(&def.params, 2, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            if target <= 0 {
                continue;
            }
            let stages = stages.get_or_insert_with(|| load_stages(state));
            let progress = wanted
                .iter()
                .filter(|id| stages.get(id.as_str()).copied().unwrap_or(0) >= need)
                .count() as i64;
            if progress <= saved_progress(state, &def.id) {
                continue;
            }
            let exists = state.get(&["medal", "medals", def.id.as_str()]).is_some();
            if !exists
                && progress < target
                && !act19side
                && !act53side
                && !act55side
                && !vec_break
                && !act38side::is_medal(&def.id)
                && !act44side::is_medal(&def.id)
                && !act46side::is_medal(&def.id)
            {
                continue;
            }
            ensure_medal_entry(state, &def.id)?;
            state.set_value(
                &["medal", "medals", def.id.as_str(), "val"],
                json!([[progress, target]]),
            )?;
            out.vals.push((def.id.clone(), progress, target));
            if progress >= target {
                state.set_i64(&["medal", "medals", def.id.as_str(), "fts"], now)?;
                out.achieved.push(def.id.clone());
            }
        }
    }
    // 累计族：先冻结基线（首次见到某计数器键时取存档里同族最高进度），再按本场增量记账。
    let derived = additive_baselines(state, &defs);
    let baselines = freeze_baselines(state, &defs, derived);
    let mut seen: HashSet<String> = HashSet::new();
    for def in defs.iter() {
        if !CUMULATIVE_BATTLE_TEMPLATES.contains(&def.template.as_str()) {
            continue;
        }
        if stats.complete_state < 2 && def.template != "TotalSimpleTokenCount" {
            continue;
        }
        let Some((key, delta)) = cumulative_battle_delta(pkg, def, stats, battle_time) else {
            continue;
        };
        if seen.insert(key.clone()) {
            bump_counter(state, &key, delta);
            out.counters.push((key, delta));
        }
    }
    if !out.counters.is_empty() {
        // 跨过目标的累计族勋章：val 写真实进度（不夹到目标位），目标位优先沿用存档冻结值。
        for def in defs.iter() {
            if !CUMULATIVE_BATTLE_TEMPLATES.contains(&def.template.as_str())
                || entry_done(state, &def.id)
            {
                continue;
            }
            let Some(key) = counter_key(&def.template, &def.params) else {
                continue;
            };
            if !seen.contains(&key) {
                continue;
            }
            let saved_target = saved_target(state, &def.id);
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
            let Some(target) = target else {
                continue;
            };
            let base = baselines.get(&key).copied().unwrap_or(0);
            let progress = base
                .saturating_add(counter_value(state, &key))
                .max(saved_progress(state, &def.id));
            let exists = state.get(&["medal", "medals", &def.id]).is_some();
            if progress < target && !exists && !balloons && !ruin && !vec_break && !act53side && !snow && !act_dp && !taichi {
                continue;
            }
            ensure_medal_entry(state, &def.id)?;
            if progress > saved_progress(state, &def.id)
                || (use_defined_target && saved_target != Some(target))
            {
                state.set_value(
                    &["medal", "medals", def.id.as_str(), "val"],
                    json!([[progress, target]]),
                )?;
                out.vals.push((def.id.clone(), progress, target));
            }
            if progress >= target {
                state.set_i64(&["medal", "medals", def.id.as_str(), "fts"], now)?;
                out.achieved.push(def.id.clone());
            }
        }
    }
    // 集齐章属于最后一枚前置章完成的同一事件，连同原章一起返回给 WAL 记录。
    let collections = settle_collection_medals(state, pkg, now, &out.achieved)?;
    out.achieved.extend(collections);
    mark_pending_finished(state, &out.achieved);
    Ok(out)
}

/// WAL 重放前冻结累计基线。
///
/// 在恢复第一条战斗累计记录之前调用：先冻结原存档基线，再回填累计计数/val。
/// 若先恢复 val 再推导基线，恢复值会被当成新的历史进度，与计数器重复相加。
pub fn prepare_battle_medal_replay(state: &mut PlayerState, pkg: &Package, now: i64) {
    let defs = medal_defs(pkg, now);
    let derived = additive_baselines(state, &defs);
    freeze_baselines(state, &defs, derived);
}

/// 每条 WAL 只能记账一次；调用方以快照/WAL 序列边界保证这一点。
pub fn apply_battle_counters(state: &mut PlayerState, counters: &[(String, i64)]) {
    for (key, delta) in counters {
        bump_counter(state, key, *delta);
    }
}

/// WAL 重放：恢复战斗结算写入的 `val`（累计族达成时的冻结值 + 活动关卡章的部分进度）。
///
/// 只前移不后退：重放重试/快照已包含更高进度时保持原值。活动关卡章（PassStageSome）
/// 的进度可能尚未达成（progress < target），因此不能再要求 progress >= target；
/// 但「存档里本来没有这条」时只允许达成态创建，避免重放凭空补出半程进度条目。
pub fn apply_battle_medal_vals(
    state: &mut PlayerState,
    vals: &[(String, i64, i64)],
) -> Result<(), RuleError> {
    for (medal_id, progress, target) in vals {
        if *target <= 0 || *progress <= 0 {
            continue;
        }
        let exists = state.get(&["medal", "medals", medal_id.as_str()]).is_some();
        if !exists && *progress < *target {
            continue;
        }
        ensure_medal_entry(state, medal_id)?;
        if *progress > saved_progress(state, medal_id) {
            state.set_value(
                &["medal", "medals", medal_id.as_str(), "val"],
                json!([[progress, target]]),
            )?;
        }
    }
    Ok(())
}

/// WAL 重放：按战斗结算记下的勋章 id 补写 fts（已是达成态则跳过，幂等）。
///
/// 返回本次真正补写 fts 的 id。重放没有稳定的响应边界（发生在物化/首个请求之前，
/// 且崩溃重试可能重复执行），调用方只应记录日志，不要据此下发 push。
pub fn apply_battle_medals(
    state: &mut PlayerState,
    medal_ids: &[String],
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let mut applied = Vec::new();
    for medal_id in medal_ids {
        if entry_done(state, medal_id) {
            continue;
        }
        ensure_medal_entry(state, medal_id)?;
        state.set_i64(&["medal", "medals", medal_id.as_str(), "fts"], now)?;
        applied.push(medal_id.clone());
    }
    // 重放补写 fts 同样是一次「达成事件」：落 pending，崩溃恢复后的下一轮 refresh
    // 仍能结算集齐章（QA4 §4 M1 的 WAL 重放臂）。
    if !applied.is_empty() {
        mark_pending_finished(state, &applied);
    }
    Ok(applied)
}
