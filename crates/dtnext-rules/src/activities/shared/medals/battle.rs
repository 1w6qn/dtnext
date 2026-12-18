//! 从战报识别活动窗口、单场达成条件与累计进度。这里不读取或写入玩家存档。

use dtnext_data::Package;
use dtnext_rules_core::activity;
use dtnext_rules_core::medal::{
    ACTIVITY_BASIC_INFO, ACTIVITY_TABLE, MedalDef, act38side, act44side, act46side,
    counter_key, param_num, stage_activity, stage_activity_id, stat_number,
};
use serde_json::Value;

use crate::activities::shared::battle::MedalEvent;
use super::{in_activity_window, split_stat_list};

mod cumulative;
mod single;

pub(crate) use cumulative::{CUMULATIVE_BATTLE_TEMPLATES, cumulative_battle_delta};
pub(crate) use single::{BATTLE_MEDAL_TEMPLATES, SingleAward};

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

impl BattleMedalStats<'_> {
    pub(crate) fn event(&self, pkg: &Package, started_at: i64, now: i64) -> Option<MedalEvent> {
        let mut event = MedalEvent::resolve(
            pkg, self.stage_id, stage_activity_id(self.stage_id), self.complete_state, started_at, now,
        )?;
        // 没有归属的关卡仍能满足通用单场条件，活动关卡进度则须有明确的开放窗口。
        event.open = event.open.or_else(|| {
            stage_activity(pkg, self.stage_id)
                .map(|activity| medal_activity_open(pkg, activity, event.time))
        });
        (event.open != Some(false)).then_some(event)
    }
}

pub(crate) struct StageRule {
    pub wanted: Vec<String>,
    pub need: i64,
    pub target: i64,
    pub partial: bool,
}

impl MedalEvent {
    pub(crate) fn stage_rule(&self, def: &MedalDef, stats: &BattleMedalStats<'_>) -> Option<StageRule> {
        let need = param_num(&def.params, 0, 1);
        if stats.complete_state < need || self.open != Some(true) {
            return None;
        }
        let wanted = split_stat_list(def.params.get(1).map(String::as_str).unwrap_or(""));
        if !wanted.is_empty() && !wanted.iter().any(|id| id == stats.stage_id) {
            return None;
        }
        let target = match param_num(&def.params, 2, 0) {
            value if value > 0 => value,
            _ => wanted.len() as i64,
        };
        let partial = self.partial_stages || act38side::is_medal(&def.id)
            || act44side::is_medal(&def.id) || act46side::is_medal(&def.id);
        (target > 0).then_some(StageRule { wanted, need, target, partial })
    }
}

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
    let window = |record| in_activity_window(record, now);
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
    if matches!(activity, activity::act44side::ORIGINAL | activity::act44side::RERUN) {
        return crate::act44side::stage_belongs(stats.stage_id)
            && activity::act44side::active_id(pkg, now, false) == Some(activity);
    }
    if matches!(activity, activity::act46side::ORIGINAL | activity::act46side::RERUN) {
        return activity::act46side::stage_belongs(stats.stage_id)
            && activity::act46side::edition_at(pkg, now, false) == Some(activity);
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

/// 参数里的关卡清单（分号分隔）是否包含本场关卡；清单为空视为不限关卡。
fn stage_in_spec(spec: &str, stage_id: &str) -> bool {
    let list = split_stat_list(spec);
    list.is_empty() || list.iter().any(|want| want == stage_id)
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

/// 资源条件写作 fall_down；客户端统计用 FALLDOWN，历史战报也可能保留小写投影。
fn fall_down_count(enemy_stats: &Value, enemy_ids: &[String]) -> i64 {
    let native = enemy_stats
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            let Some(key) = row.get("Key") else {
                return false;
            };
            key["counterType"].as_str() == Some("FALLDOWN")
                && (enemy_ids.is_empty()
                    || key["enemyId"]
                        .as_str()
                        .is_some_and(|id| enemy_ids.iter().any(|want| want == id)))
                && stat_number(key.get("isInvalidKilled")) == 0
        })
        .map(|row| stat_number(row.get("Value")).max(0))
        .fold(0i64, i64::saturating_add);
    // 同一场可带两种投影，不应把同一组坠落计两次。
    native.max(enemy_stat_value(enemy_stats, enemy_ids, "fall_down"))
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
