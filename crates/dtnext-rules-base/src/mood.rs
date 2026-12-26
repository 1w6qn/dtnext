//! changeScale 以 raw AP/秒计，1 点/时对应 100。官服三人制造站实测为 -55，扣除人数减免 +10 后基础值为 -65。
//! 基建时钟启用后，中枢全员恢复按持有者求和，不能重复计入 global 的最大单份值。
use super::skill_text::{character_name, room_has_name, stat_values, term_member_names};
pub use crate::building_skills::active_buffs_with_slot_selection;
pub use crate::building_skills::{active_buffs, buff_group_key, ActiveBuff};
use crate::building_skills::{Operator, BUFFS_CONTAINER, BUILDING_TABLE};
use crate::building_timeline::ActivationFlag;
use crate::room::RoomSlot;
use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};

mod control;
mod dorm;
mod projection;
mod room_cost;

pub(super) use control::control_trade_limit;
pub use control::matches_described_faction;
use control::{
    control_coefficient_value, control_projection_from_active, control_target_room,
    parse_faction_term, resource_scaled_control_value, room_product_family, write_i64_count,
    RoomOccupancy,
};
pub use control::{
    control_static_skill_scope_enabled, control_training_scope_enabled,
    enable_control_static_skill_scope, enable_control_training_scope, parse_percent_values,
    ControlProjection, CONTROL_EXPANSION, CONTROL_FACTION_MOOD, CONTROL_FACTION_ROSTER,
    CONTROL_TRADE_THRESHOLD,
};
pub use dorm::exchange_dorm_pair;
use dorm::keyword_text;
pub use dorm::{
    apply_dorm_mood_exchange, classify_dorm_scope, dorm_lock_enabled, enable_dorm_lock,
    sub_profession_keyword, sum_by_group_max, DormBuffEntry, DormBuffSplit, DormConditionKind,
    DormConditional, DormScope, DORM_MEASURE_SCOPE, DORM_SCOPE_FIX, DORM_SELF_COUNT_FIX,
};
use projection::project_mood;

mod control_ceiling;
pub(crate) use control_ceiling::{
    manufacture_control_ceiling, trade_control_ceiling, ControlBound, Hunt,
};

pub const MAX_AP: i64 = 8_640_000;
pub const BUILDING_AP_FIX: ActivationFlag = ActivationFlag(&["building", "preciseApReadSince"]);
const MANUFACTURE_SELF_COST_ELIMINATION_FIX: &[&str] =
    &["building", "manufactureSelfCostEliminationFixAt"];

activation_switch!(
    MANUFACTURE_SELF_COST_ELIMINATION_FIX,
    manufacture_self_cost_elimination_fix_enabled,
    enable_manufacture_self_cost_elimination_fix,
);

/// 时间结算可能写入小数心情，读取时按时钟版本保留精度。
pub fn read_building_ap(state: &mut PlayerState, key: &str) -> Option<f64> {
    let path = ["building", "chars", key, "ap"];
    if let Some(ap) = state.get_i64(&path) {
        Some(ap as f64)
    } else if BUILDING_AP_FIX.enabled(state) {
        state.get_f64(&path)
    } else {
        None
    }
}
pub const WORK_BASE_SCALE: i64 = -65;
const STANDARD_WORK_COST: i64 = 100;
pub const DORM_BASE_POINTS: f64 = 1.5;
pub const DORM_PER_LEVEL_POINTS: f64 = 0.1;
pub const DORM_PER_COMFORT_POINTS: f64 = 0.0004;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoodOutcome {
    pub changed: usize,
    pub considered: usize,
}

pub fn work_consumes(room_type: &str) -> bool {
    matches!(
        room_type,
        "MANUFACTURE" | "TRADING" | "WORKSHOP" | "MEETING" | "HIRE" | "POWER"
    )
}

pub fn headcount_relief(headcount: usize) -> i64 {
    match headcount {
        0 | 1 => 0,
        2 => 5,
        _ => 10,
    }
}

pub fn parse_vup_values(description: &str) -> Vec<f64> {
    parse_tagged_values(description, "vup")
}

fn parse_vdown_values(description: &str) -> Vec<f64> {
    parse_tagged_values(description, "vdown")
}

fn parse_tagged_values(description: &str, kind: &str) -> Vec<f64> {
    stat_values(description, 0)
        .filter(|value| value.kind == kind)
        .filter_map(|value| value.raw.parse().ok())
        .collect()
}

/// 心情点数 → raw AP（1 点 = 360000 AP，上限 24 点）。
pub const MOOD_AP_PER_POINT: i64 = 360_000;

const MANPOWER_DISPLAY_FACTOR: &str = "ManpowerDisplayFactor";

/// 旧表缺字段时沿用既有 AP 单位，未转换存档前不能采用不一致的新单位。
pub fn validate_raw_mood_scale(package: &Package) -> RuleResult {
    let Some(field) = package
        .root_class(BUILDING_TABLE)
        .and_then(|class| class.field(MANPOWER_DISPLAY_FACTOR))
    else {
        return Ok(());
    };
    if !field.kind.is_integer() {
        return Err(RuleError::internal(format!(
            "基建内容包 {MANPOWER_DISPLAY_FACTOR} 的类型 {} 不是整数",
            field.ty,
        )));
    }
    let actual = package
        .root(BUILDING_TABLE)
        .and_then(|root| root.i64(MANPOWER_DISPLAY_FACTOR))
        .ok_or_else(|| {
            RuleError::internal(format!(
                "基建内容包声明了 {MANPOWER_DISPLAY_FACTOR}，但未能读取其值",
            ))
        })?;
    if actual != MOOD_AP_PER_POINT {
        return Err(RuleError::internal(format!(
            "基建内容包 {MANPOWER_DISPLAY_FACTOR}={actual}，排班快照使用每点 {MOOD_AP_PER_POINT} raw AP；未转换快照，停止排班",
        )));
    }
    Ok(())
}

/// 每小时消耗修正与档位反号，例如 +0.25 点/时对应 -25。
pub fn parse_mood_cost_points(description: &str) -> Option<f64> {
    let anchor = description.find("心情每小时消耗")?;
    let rest = &description[anchor..];
    parse_next_stat_tag(rest).map(|(_kind, value)| value)
}

pub fn parse_room_wide_relief_points(description: &str) -> Option<f64> {
    if !description.contains("心情每小时消耗") {
        return None;
    }
    let room_wide = description.contains("所有干员") || description.contains("全体干员");
    if !room_wide {
        return None;
    }
    let anchor = description.find("心情每小时消耗")?;
    let (_kind, value) = parse_next_stat_tag(&description[anchor..])?;
    if value < 0.0 {
        Some(-value)
    } else {
        None
    }
}

pub fn parse_control_dorm_points(description: &str) -> Option<f64> {
    if !description.contains("宿舍") || !description.contains("干员的心情每小时恢复") {
        return None;
    }
    let anchor = description.find("干员的心情每小时恢复")?;
    let (_kind, value) = parse_next_stat_tag(&description[anchor..])?;
    if value > 0.0 {
        Some(value)
    } else {
        None
    }
}

pub fn parse_mood_eliminate(description: &str) -> bool {
    description.contains("消除") && description.contains("心情消耗")
}

fn parse_next_stat_tag(text: &str) -> Option<(&str, f64)> {
    let tag = stat_values(text, 0).next()?;
    Some((tag.kind, tag.raw.parse().ok()?))
}

struct MoodProjection {
    pub outcome: MoodOutcome,
    pub active: HashMap<i64, Vec<ActiveBuff>>,
    pub slots: Vec<RoomSlot>,
    pub highest_per_slot: bool,
}

fn skill_mood_cost<'a>(active: impl IntoIterator<Item = &'a ActiveBuff>) -> f64 {
    let mut best: BTreeMap<&str, (f64, i64, i64)> = BTreeMap::new();
    for buff in active {
        let Some(points) = parse_mood_cost_points(&buff.description) else {
            continue;
        };
        // 房间级减免由调用方按房间统一应用，不重复计入持有者自身。
        if parse_room_wide_relief_points(&buff.description).is_some() {
            continue;
        }
        let key = buff_group_key(&buff.buff_id);
        let higher = match best.get(key) {
            None => true,
            Some((_, prev_phase, prev_level)) => {
                (buff.cond_phase, buff.cond_level) > (*prev_phase, *prev_level)
            }
        };
        if higher {
            best.insert(key, (points, buff.cond_phase, buff.cond_level));
        }
    }
    best.values().map(|(points, _, _)| *points).sum()
}

pub fn points_to_scale(points: f64) -> i64 {
    (points * 100.0).round() as i64
}

/// 缺包时不能用基础值覆盖技能修正。训练室按专精单独结算。
pub fn recompute_char_scales_at(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> RuleResult<MoodOutcome> {
    recompute_char_scales_inner(state, package, now, true)
}

/// 贸易方案手动设置的库存上限不能被自动房间投影覆盖。
pub fn refresh_trade_solution_mood(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<MoodOutcome> {
    recompute_char_scales_inner(state, Some(package), now, false)
}

fn recompute_char_scales_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    project_room_outputs: bool,
) -> RuleResult<MoodOutcome> {
    let Some(package) = package else {
        return Ok(MoodOutcome::default());
    };
    crate::specialization::reconcile_training_staffing(state, package)?;
    let Some(MoodProjection {
        outcome,
        active,
        slots,
        highest_per_slot,
    }) = project_mood(state, package, now, project_room_outputs)?
    else {
        return Ok(MoodOutcome::default());
    };
    if highest_per_slot {
        crate::accrue::project_labor_speed(state)?;
        if now > 0 {
            crate::accrue::refresh_hire_timeline(state, package, now)?;
        }
    }
    crate::recycle::project(state, package, now, &active)?;
    crate::specialization::refresh_training_speeds(state, now)?;

    // 资源点房间投影（官方线格式把技能产出落在持有者所在房间的 buff.point）。
    crate::resource_points::write_from_active(state, &slots, &active, Some(package))?;
    crate::clue::tendency::reconcile(state, &slots, &active, now)?;

    Ok(outcome)
}
