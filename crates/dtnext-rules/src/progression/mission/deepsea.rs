//! 愚人号各版本的任务进度、代币与战斗条件。

use dtnext_rules_core::tables::{RETRO_ACT_LIST, RETRO_TABLE};
use super::*;

const DEEPSEA_ORIGINAL: &str = "act17side";
const DEEPSEA_RERUN: &str = "act17sre";
const DEEPSEA_RETRO: &str = "permanent_sub_4_Stultifera_Navis";
const DEEPSEA_COMPASS: &str = "act17side_token_compass";

pub(crate) struct DeepSeaBattleMissionCtx<'a> {
    pub activity_id: &'a str,
    pub stage_id: &'a str,
    pub complete_state: i64,
    pub is_practice: bool,
    pub enemy_stats: &'a Value,
    pub extra_info: &'a Value,
    pub tech_tree_ids: &'a [String],
    pub tech_recorded: bool,
    pub compass_gain: i64,
}

fn deepsea_mission_group(activity_id: &str) -> Option<&'static str> {
    match activity_id {
        DEEPSEA_ORIGINAL | DEEPSEA_RETRO => Some(DEEPSEA_ORIGINAL),
        DEEPSEA_RERUN => Some(DEEPSEA_RERUN),
        _ => None,
    }
}

fn deepsea_mission_target(meta: &MissionDef) -> Option<i64> {
    let param = |index| param_at(meta, index);
    match (meta.template.as_str(), param(0)) {
        ("CompleteAnyStage", "0")
        | ("CompleteStageWithTechTree", "0")
        | ("CompleteStageCondition", "8" | "10" | "11" | "14" | "15") => Some(1),
        ("CompleteStageAct", "0" | "1") | ("ActivityCoinGain", "0") => param(2).parse().ok(),
        ("StageWithCondition", "0") => param(3).parse().ok(),
        _ => None,
    }
    .filter(|target| *target > 0)
}

/// 首开与复刻使用各自的任务 id；插曲地图的宝箱继续引用首开的任务。
pub(crate) fn deepsea_mission_ready(
    state: &mut PlayerState,
    pkg: &Package,
    activity_id: &str,
    mission_id: &str,
) -> bool {
    let Some(group_id) = deepsea_mission_group(activity_id) else {
        return false;
    };
    let Some(meta) = activity_mission(pkg, mission_id) else {
        return false;
    };
    if meta.mission_group != group_id || !conditions_met(state, pkg, &meta) {
        return false;
    }
    state_of(state, &meta.ty, mission_id) == MISSION_STATE_CLAIMED
        || progress_full(state, &meta)
        || (meta.template == "CompleteAnyStage" && evaluate_value(state, pkg, &meta) >= 1)
}

fn update_deepsea_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    mut advance: impl FnMut(&MissionDef) -> i64,
) -> Result<usize, RuleError> {
    let Some(group_id) = deepsea_mission_group(activity_id) else {
        return Ok(0);
    };
    let in_window = if activity_id == DEEPSEA_RETRO {
        pkg.record(RETRO_TABLE, RETRO_ACT_LIST, activity_id)
            .and_then(|act| act.i64("StartTime"))
            .is_some_and(|start| start >= 0 && now >= start)
    } else {
        pkg.record(ACTIVITY_TABLE, "BasicInfo", activity_id)
            .is_some_and(|act| {
                matches!((act.i64("StartTime"), act.i64("EndTime")),
                    (Some(start), Some(end)) if start >= 0 && start <= now && now <= end)
            })
    };
    if !in_window {
        return Ok(0);
    }
    let Some(group) = activity_group(pkg, group_id) else {
        return Ok(0);
    };
    if !group_unlocked(state, &group) {
        return Ok(0);
    }
    let mut touched = 0;
    for row in group_mission_rows(pkg, group_id) {
        let Some(id) = row.str("Id") else {
            continue;
        };
        if !group.mission_ids.iter().any(|mission_id| mission_id == id)
            || state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED
        {
            continue;
        }
        let meta = meta_from_record(pkg, id, &row, Some(ACTIVITY_MISSION_TYPE));
        if (activity_id == DEEPSEA_RETRO && meta.template == "ActivityCoinGain")
            || (meta.count_end_ts >= 0 && now > meta.count_end_ts)
            || !conditions_met(state, pkg, &meta)
        {
            continue;
        }
        let Some(target) = deepsea_mission_target(&meta) else {
            continue;
        };
        let current = saved_value(state, &meta);
        let value = if meta.template == "CompleteAnyStage" {
            current.max(evaluate_value(state, pkg, &meta))
        } else {
            current.saturating_add(advance(&meta))
        };
        touched += usize::from(write_node(state, &meta, MISSION_STATE_ACTIVE, target, value)?);
    }
    Ok(touched)
}

pub(crate) fn refresh_deepsea_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> Result<usize, RuleError> {
    update_deepsea_missions(state, pkg, now, activity_id, |_| 0)
}

fn deepsea_coin_progress(meta: &MissionDef, activity_id: &str, item_id: &str, count: i64) -> i64 {
    if meta.template == "ActivityCoinGain"
        && param_at(meta, 0) == "0"
        && param_at(meta, 1) == activity_id
        && param_at(meta, 3) == item_id
    {
        return count.max(0);
    }
    0
}

pub(crate) fn on_deepsea_coin_gain(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    item_id: &str,
    count: i64,
) -> Result<usize, RuleError> {
    if activity_id != DEEPSEA_ORIGINAL || count <= 0 || item_id != DEEPSEA_COMPASS {
        return Ok(0);
    }
    update_deepsea_missions(state, pkg, now, activity_id, |meta| {
        deepsea_coin_progress(meta, activity_id, item_id, count)
    })
}

pub(super) fn deepsea_stat_count(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or(0)
        .max(0)
}

pub(crate) fn activity_battle_event_count(extra: &Value, enemies: &Value, unit: &str, event: &str) -> i64 {
    if let Some(value) = extra.get(format!("SIMPLE,{unit},{event}")) {
        return deepsea_stat_count(value);
    }
    if event != "killed" {
        return 0;
    }
    // 战报缺少自定义击杀事件时，按同一敌人的有效死亡数回算。
    enemies
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let key = entry.get("Key")?;
            if key["enemyId"].as_str() != Some(unit)
                || !matches!(key["counterType"].as_str(), Some("HP_ZERO" | "FALLDOWN"))
                || key["isInvalidKilled"].as_bool() == Some(true)
                || deepsea_stat_count(&key["isInvalidKilled"]) != 0
            {
                return None;
            }
            Some(deepsea_stat_count(&entry["Value"]))
        })
        .fold(0, i64::saturating_add)
}

pub(super) fn activity_stage_condition(meta: &MissionDef, extra_info: &Value) -> bool {
    let Some(info) = extra_info.as_object() else {
        return false;
    };
    let param = |index| param_at(meta, index);
    let limit = |index| param(index).parse::<i64>().ok().filter(|value| *value >= 0);
    let sum_matching = |stat: &str| {
        info.iter()
            .filter(|(key, _)| key.contains(stat))
            .map(|(_, value)| deepsea_stat_count(value))
            .fold(0i64, i64::saturating_add)
    };
    match param(0) {
        "8" => limit(5).is_some_and(|need| {
            info.iter().any(|(key, value)| {
                key.contains(param(3))
                    && key.contains(param(4))
                    && deepsea_stat_count(value) >= need
            })
        }),
        "10" => limit(4).is_some_and(|need| sum_matching(param(3)) >= need),
        "11" => limit(4).is_some_and(|max| sum_matching(param(3)) <= max),
        "14" => limit(3).is_some_and(|need| {
            info.keys().filter(|key| key.contains(param(4))).count() >= need as usize
        }),
        "15" => limit(3).is_some_and(|max| sum_matching(param(4)) <= max),
        _ => false,
    }
}

fn deepsea_battle_progress(meta: &MissionDef, ctx: &DeepSeaBattleMissionCtx<'_>) -> i64 {
    let param = |index| param_at(meta, index);
    let reaches = |index| param(index).parse().is_ok_and(|gate: i64| ctx.complete_state >= gate);
    let stage_matches = |index| param(index).split('^').any(|stage| stage == ctx.stage_id);
    match (meta.template.as_str(), param(0)) {
        ("CompleteStageAct", "0") => i64::from(stage_matches(1)),
        ("CompleteStageAct", "1") => i64::from(stage_matches(1) && reaches(3)),
        ("StageWithCondition", "0") if stage_matches(1) => ctx
            .enemy_stats
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| {
                let key = &row["Key"];
                key["enemyId"].as_str() == Some(param(2))
                    && key["counterType"].as_str() == Some("HP_ZERO")
            })
            .map(|row| deepsea_stat_count(&row["Value"]))
            .fold(0i64, i64::saturating_add),
        ("CompleteStageCondition", _) if stage_matches(2) && reaches(1) => {
            i64::from(activity_stage_condition(meta, ctx.extra_info))
        }
        ("CompleteStageWithTechTree", "0") if ctx.tech_recorded && stage_matches(2) && reaches(1) => {
            let equipped = param(3)
                .split(';')
                .filter(|tech| ctx.tech_tree_ids.iter().any(|id| id.as_str() == *tech))
                .count();
            i64::from(param(4).parse().is_ok_and(|max: usize| equipped <= max))
        }
        ("ActivityCoinGain", "0") => {
            deepsea_coin_progress(meta, ctx.activity_id, DEEPSEA_COMPASS, ctx.compass_gain)
        }
        _ => 0,
    }
}

pub(crate) fn on_deepsea_battle_finish(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ctx: &DeepSeaBattleMissionCtx<'_>,
) -> Result<usize, RuleError> {
    if ctx.is_practice || ctx.complete_state < 2 {
        return Ok(0);
    }
    update_deepsea_missions(state, pkg, now, ctx.activity_id, |meta| {
        deepsea_battle_progress(meta, ctx)
    })
}
