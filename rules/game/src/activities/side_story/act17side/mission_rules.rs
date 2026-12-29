use dtnext_rules_core::prelude::*;
use crate::activities::missions::*;

const DEEPSEA_ORIGINAL: &str = "act17side";
const DEEPSEA_RERUN: &str = "act17sre";
const DEEPSEA_RETRO: &str = "permanent_sub_4_Stultifera_Navis";
const DEEPSEA_COMPASS: &str = "act17side_token_compass";

pub(crate) struct DeepSeaBattleMissionCtx<'a> {
    pub activity_id: &'a str,
    pub stage_id: &'a str,
    pub complete_state: i64,
    pub runs: i64,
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
    let group_id = some_or!(deepsea_mission_group(activity_id), return false);
    let meta = some_or!(activity_mission(pkg, mission_id), return false);
    if meta.mission_group != group_id || !conditions_met(state, pkg, &meta) {
        return false;
    }
    state_of(state, &meta.ty, mission_id) == MISSION_STATE_CLAIMED
        || progress_full(state, &meta)
        || (meta.template == "CompleteAnyStage" && stage_progress(state, &meta) >= 1)
}

fn update_deepsea_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    mut advance: impl FnMut(&MissionDef) -> i64,
) -> RuleResult<usize> {
    let group_id = some_or!(deepsea_mission_group(activity_id), return Ok(0));
    let in_window = if activity_id == DEEPSEA_RETRO {
        pkg.retro_activity(activity_id)
            .and_then(|act| act.i64("StartTime"))
            .is_some_and(|start| start >= 0 && now >= start)
    } else {
        pkg.activity_info(activity_id)
            .is_some_and(|act| {
                matches!((act.i64("StartTime"), act.i64("EndTime")),
                    (Some(start), Some(end)) if start >= 0 && start <= now && now <= end)
            })
    };
    if !in_window {
        return Ok(0);
    }
    let group = some_or!(activity_group(pkg, group_id), return Ok(0));
    if !group_unlocked(state, &group) {
        return Ok(0);
    }
    let mut touched = 0;
    for row in group_mission_rows(pkg, group_id) {
        let id = some_or!(row.str("Id"), continue);
        if !group.mission_ids.iter().any(|mission_id| mission_id == id)
            || state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED
        {
            continue;
        }
        let meta = meta_from_record(id, &row, Some(ACTIVITY_MISSION_TYPE))
            .or_internal("愚人号任务定义无效")?;
        if (activity_id == DEEPSEA_RETRO && meta.template == "ActivityCoinGain")
            || (meta.count_end_ts >= 0 && now > meta.count_end_ts)
            || !conditions_met(state, pkg, &meta)
        {
            continue;
        }
        let target = some_or!(deepsea_mission_target(&meta), continue);
        let current = saved_value(state, &meta);
        let value = if meta.template == "CompleteAnyStage" {
            current.max(stage_progress(state, &meta))
        } else {
            current.saturating_add(advance(&meta))
        };
        touched += usize::from(set_node(state, &meta, MISSION_STATE_ACTIVE, target, value)?);
    }
    Ok(touched)
}

pub(crate) fn refresh_deepsea_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> RuleResult<usize> {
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
) -> RuleResult<usize> {
    if activity_id != DEEPSEA_ORIGINAL || count <= 0 || item_id != DEEPSEA_COMPASS {
        return Ok(0);
    }
    update_deepsea_missions(state, pkg, now, activity_id, |meta| {
        deepsea_coin_progress(meta, activity_id, item_id, count)
    })
}

fn deepsea_battle_progress(meta: &MissionDef, ctx: &DeepSeaBattleMissionCtx<'_>) -> i64 {
    let param = |index| param_at(meta, index);
    let reaches = |index| param(index).parse().is_ok_and(|gate: i64| ctx.complete_state >= gate);
    let stage_matches = |index| param(index).split('^').any(|stage| stage == ctx.stage_id);
    match (meta.template.as_str(), param(0)) {
        ("CompleteStageAct", _) if stage::clear::matches_clear(meta, ctx.stage_id, ctx.complete_state) => {
            ctx.runs
        }
        ("StageWithCondition", "0") if stage_matches(1) => {
            dtnext_rules_core::battle_stats::enemy_total(ctx.enemy_stats, "killed", |id| id == param(2))
                .saturating_mul(ctx.runs)
        }
        ("CompleteStageCondition", _) => i64::from(stage::records::battle_threshold(
            meta, ctx.stage_id, ctx.complete_state, ctx.extra_info, ctx.enemy_stats,
        )),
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
) -> RuleResult<usize> {
    if ctx.is_practice || !rank_passed(ctx.complete_state) {
        return Ok(0);
    }
    update_deepsea_missions(state, pkg, now, ctx.activity_id, |meta| {
        deepsea_battle_progress(meta, ctx)
    })
}
