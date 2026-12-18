//! 换班时重算心情速率与房间技能。changeScale 单位为 raw AP/秒，1 点/时对应 100。
//! 官服三人制造站实测为 -55，已含人数减免 +10，工作房基础值取 -65。
//! 宿舍单体恢复锁定施放者之外心情最低的成员，均分恢复只计心情未满者。
//! 启用基建时钟后，中枢全员恢复按持有者总和结算，不能重复计入 global 的最大单份值。
//! 加工站配方成本由 workshop_synth 结算，房间速度由 room_speed 计算。
use std::collections::{BTreeMap, HashMap, HashSet};

use dtnext_data::Package;
use dtnext_state::PlayerState;

use super::skill_text::{character_name, room_has_name, term_member_names};
use crate::RuleError;
pub use crate::building_skills::{
    active_buffs, buff_group_key, normalize_room_type, room_flag_of, ActiveBuff,
};
pub use crate::building_skills::active_buffs_with_slot_selection;
use crate::building_skills::{BUFFS_CONTAINER, BUILDING_TABLE};

mod control;
mod dorm;
mod room_cost;

use control::{
    char_in_faction, control_aegir_personal_rate, control_coefficient_value,
    control_projection_from_active, control_room_mood_penalty, control_room_products,
    control_target_room, FactionKind, parse_faction_term, resource_scaled_control_value,
    room_product_family, RoomOccupancy, training_specialization_active,
    write_control_projection, write_i64_count,
};
pub use control::{
    control_expansion_enabled, control_faction_mood_enabled, control_faction_roster_enabled,
    control_static_skill_scope_enabled, control_trade_threshold_enabled,
    control_training_scope_enabled, ControlProjection, enable_control_expansion,
    enable_control_faction_mood, enable_control_faction_roster,
    enable_control_static_skill_scope, enable_control_trade_threshold,
    enable_control_training_scope, parse_percent_values, recompute_control_projection,
};
pub use control::matches_described_faction;
pub(super) use control::control_trade_limit;
pub use dorm::{
    apply_dorm_mood_exchange, classify_dorm_scope, dorm_lock_enabled,
    dorm_measure_scope_enabled, dorm_self_count_fix_enabled, dorm_skill_scope_fix_enabled,
    DormBuffEntry, DormBuffSplit, DormConditional, DormConditionKind, DormScope,
    enable_dorm_lock, enable_dorm_measure_scope, enable_dorm_self_count_fix,
    enable_dorm_skill_scope_fix, split_dorm_buffs, sub_profession_keyword, sum_by_group_max,
};
use dorm::{dorm_bonuses, dorm_census, dorm_control, dorm_scale, keyword_text, write_dorm_projection};
pub use dorm::exchange_dorm_pair;
use room_cost::{allows_long_order_cost, is_cost_room, write_room_ap_cost};
pub use room_cost::apply_room_ap_cost_projection;

mod control_ceiling;
pub(crate) use control_ceiling::{manufacture_control_ceiling, trade_control_ceiling, trade_control_ceiling_with_mandatory};

/// 心情上限（raw AP）。
pub const MAX_AP: i64 = 8_640_000;
const BUILDING_AP_FIX: &[&str] = &["building", "preciseApReadSince"];
const MANUFACTURE_SELF_COST_ELIMINATION_FIX: &[&str] = &["building", "manufactureSelfCostEliminationFixAt"];

pub fn building_ap_fix_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, BUILDING_AP_FIX).is_some()
}

pub fn enable_building_ap_fix(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, BUILDING_AP_FIX, now)?;
    Ok(())
}
pub fn manufacture_self_cost_elimination_fix_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, MANUFACTURE_SELF_COST_ELIMINATION_FIX).is_some()
}

pub fn enable_manufacture_self_cost_elimination_fix(
    state: &mut PlayerState,
    now: i64,
) -> Result<(), RuleError> {
    if !manufacture_self_cost_elimination_fix_enabled(state) {
        crate::ext::ext_set_i64(state, MANUFACTURE_SELF_COST_ELIMINATION_FIX, now)?;
    }
    Ok(())
}

/// 时间结算可能写入小数心情，读取时按时钟版本保留精度。
pub fn read_building_ap(state: &mut PlayerState, key: &str) -> Option<f64> {
    let path = ["building", "chars", key, "ap"];
    if let Some(ap) = state.get_i64(&path) {
        Some(ap as f64)
    } else if building_ap_fix_enabled(state) {
        state.get_f64(&path)
    } else {
        None
    }
}
/// 工作房基础心情消耗（raw AP/秒，见模块文档的实测口径）。
pub const WORK_BASE_SCALE: i64 = -65;
const STANDARD_WORK_COST: i64 = 100;
/// 宿舍基础恢复的结构项（点/小时）：1.5 + 0.1×等级 + 氛围×0.0004。
pub const DORM_BASE_POINTS: f64 = 1.5;
pub const DORM_PER_LEVEL_POINTS: f64 = 0.1;
pub const DORM_PER_COMFORT_POINTS: f64 = 0.0004;

/// 重算结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoodOutcome {
    /// 档位发生变化的干员数。
    pub changed: usize,
    /// 参与计算的干员数（building.chars 中的条目数）。
    pub considered: usize,
}

/// 工作房是否消耗心情（CONTROL/TRAINING/其他不消耗）。
pub fn work_consumes(room_type: &str) -> bool {
    matches!(
        room_type,
        "MANUFACTURE" | "TRADING" | "WORKSHOP" | "MEETING" | "HIRE" | "POWER"
    )
}

/// 头数心情减免（raw AP/秒）：制造/贸易 2 人 +5、3 人及以上 +10。
pub fn headcount_relief(headcount: usize) -> i64 {
    match headcount {
        0 | 1 => 0,
        2 => 5,
        _ => 10,
    }
}

/// 描述里所有 `<@cc.vup>N</>` 数值（按出现顺序，点/小时）。
pub fn parse_vup_values(description: &str) -> Vec<f64> {
    parse_tagged_values(description, "<@cc.vup>")
}

fn parse_vdown_values(description: &str) -> Vec<f64> {
    parse_tagged_values(description, "<@cc.vdown>")
}

fn parse_tagged_values(description: &str, marker: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut rest = description;
    while let Some(start) = rest.find(marker) {
        let after = &rest[start + marker.len()..];
        let Some(end) = after.find('<') else { break };
        if let Ok(value) = after[..end].trim().parse::<f64>() {
            out.push(value);
        }
        rest = &after[end..];
    }
    out
}

/// 心情点数 → raw AP（1 点 = 360000 AP，上限 24 点）。
pub const MOOD_AP_PER_POINT: i64 = 360_000;

const MANPOWER_DISPLAY_FACTOR: &str = "ManpowerDisplayFactor";

/// Planning uses the persisted raw-AP unit for points, rates and thresholds.
/// A legacy schema without this field keeps the historical unit. A declared
/// value must agree; no save conversion has taken place.
pub fn validate_raw_mood_scale(package: &Package) -> Result<(), RuleError> {
    use dtnext_data::Kind;
    use dtnext_rules_core::tables::BUILDING_ROOT_CLASS;

    let Some(field) = package.class(BUILDING_ROOT_CLASS)
        .and_then(|class| class.field(MANPOWER_DISPLAY_FACTOR))
    else {
        return Ok(());
    };
    if !matches!(field.kind, Kind::Int(_)) {
        return Err(RuleError::internal(format!(
            "基建内容包 {MANPOWER_DISPLAY_FACTOR} 的类型 {} 不是整数", field.ty,
        )));
    }
    let actual = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)
        .and_then(|root| root.i64(MANPOWER_DISPLAY_FACTOR))
        .ok_or_else(|| RuleError::internal(format!(
            "基建内容包声明了 {MANPOWER_DISPLAY_FACTOR}，但未能读取其值",
        )))?;
    if actual != MOOD_AP_PER_POINT {
        return Err(RuleError::internal(format!(
            "基建内容包 {MANPOWER_DISPLAY_FACTOR}={actual}，排班快照使用每点 {MOOD_AP_PER_POINT} raw AP；未转换快照，停止排班",
        )));
    }
    Ok(())
}

#[cfg(test)]
mod raw_mood_scale_tests {
    use super::*;
    use std::fs;

    #[test]
    fn distinguishes_legacy_valid_mismatched_and_unreadable_building_packages() -> anyhow::Result<()> {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
        let dir = std::env::temp_dir().join(format!("dtnext-unit-{}-{unique}", std::process::id()));
        fs::create_dir(&dir)?;
        let manifest = dir.join("manifest.json");
        let schema = dir.join("schema.json");
        let data = dir.join("building.fbo");
        let result = (|| -> anyhow::Result<()> {
            fs::write(&manifest, br#"{"tables":[{"name":"building_data","file":"building.fbo"}]}"#)?;
            for (ty, value, expected) in [
                (None, Some(42_i32), None),
                (Some("enum"), Some(360_000), None),
                (Some("enum"), Some(240_000), Some("=240000")),
                (Some("enum"), Some(0), Some("=0")),
                (Some("enum"), None, Some("未能读取")),
                (Some("bool"), Some(1), Some("不是整数")),
            ] {
                let fields = ty.map_or_else(Vec::new, |ty| vec![
                    serde_json::json!({"name":MANPOWER_DISPLAY_FACTOR,"ty":ty,"slot":4}),
                ]);
                fs::write(&schema, serde_json::to_vec(&serde_json::json!({
                    "version":1,"classes":{"clz_Torappu_BuildingData":fields}
                }))?)?;
                // Root at 12, vtable at 4, optional i32 at object offset 4.
                let mut fbo = [12,0,0,0,6,0,8,0,0,0,0,0,8,0,0,0,0,0,0,0];
                if let Some(value) = value {
                    fbo[8] = 4;
                    fbo[16..].copy_from_slice(&value.to_le_bytes());
                }
                fs::write(&data, fbo)?;
                let package = Package::open_tables(&dir, &[BUILDING_TABLE])?;
                let checked = validate_raw_mood_scale(&package);
                match expected {
                    Some(fragment) => assert!(checked.expect_err("expected diagnostic").message().contains(fragment)),
                    None => checked?,
                }
            }
            Ok(())
        })();
        for path in [manifest, schema, data] {
            if path.is_file() { fs::remove_file(path)?; }
        }
        fs::remove_dir(dir)?;
        result
    }
}


/// 每小时消耗修正与档位反号，例如 +0.25 点/时对应 -25。
pub fn parse_mood_cost_points(description: &str) -> Option<f64> {
    let anchor = description.find("心情每小时消耗")?;
    let rest = &description[anchor..];
    parse_next_stat_tag(rest).map(|(_kind, value)| value)
}

/// 解析「所有/全体干员心情每小时消耗 -X」类房间级减免（点/小时，正数 = 减免）。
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

/// 解析控制中枢「所有宿舍内所有干员的心情每小时恢复 +X」（点/小时）。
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

/// 「消除…心情消耗」类描述 → 该房间基础消耗归零。
pub fn parse_mood_eliminate(description: &str) -> bool {
    description.contains("消除") && description.contains("心情消耗")
}

/// 找锚点之后第一个 \`<@cc.vup>…</>\` / \`<@cc.vdown>…</>\` 数值标签。
fn parse_next_stat_tag(text: &str) -> Option<(&'static str, f64)> {
    let (start, kind) = match (text.find("<@cc.vup>"), text.find("<@cc.vdown>")) {
        (Some(up), Some(down)) => {
            if up < down {
                (up, "vup")
            } else {
                (down, "vdown")
            }
        }
        (Some(up), None) => (up, "vup"),
        (None, Some(down)) => (down, "vdown"),
        (None, None) => return None,
    };
    let tag_len = if kind == "vup" {
        "<@cc.vup>".len()
    } else {
        "<@cc.vdown>".len()
    };
    let after = &text[start + tag_len..];
    let end = after.find('<')?;
    let raw = after[..end].trim();
    raw.parse::<f64>().ok().map(|v| (kind, v))
}

/// 保持座位顺序，排除空位和非正实例号。
fn room_staffing(state: &mut PlayerState, slot_id: &str) -> (String, i64, Vec<i64>) {
    let room_type = state
        .get_str(&["building", "roomSlots", slot_id, "roomId"])
        .unwrap_or_default();
    let level = state
        .get_i64(&["building", "roomSlots", slot_id, "level"])
        .unwrap_or(1);
    let level = if room_type == "DORMITORY" {
        crate::diy::completed_dorm_level(state, slot_id).unwrap_or(level)
    } else {
        level
    };
    if room_type == "DORMITORY" && level == 0 {
        return (room_type, level, Vec::new());
    }
    let members = state
        .get(&["building", "roomSlots", slot_id, "charInstIds"])
        .and_then(|value| value.as_array().cloned())
        .map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_i64())
                .filter(|id| *id > 0)
                .collect()
        })
        .unwrap_or_default();
    (room_type, level, members)
}

struct SlotInfo {
    room_type: String,
    level: i64,
    members: Vec<i64>,
}

struct MoodProjection {
    pub outcome: MoodOutcome,
    pub active: HashMap<i64, Vec<ActiveBuff>>,
    pub room_slots: Vec<(String, String, i64, Vec<i64>)>,
    pub highest_per_slot: bool,
}

fn project_mood(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    project_room_outputs: bool,
) -> Result<Option<MoodProjection>, RuleError> {
    let Some(slot_keys) = state.object_keys(&["building", "roomSlots"]) else {
        return Ok(None);
    };

    let mut slots: Vec<(String, SlotInfo)> = Vec::with_capacity(slot_keys.len());
    let mut assigned: HashMap<i64, usize> = HashMap::new();
    for slot_id in slot_keys {
        let (room_type, level, members) = room_staffing(state, &slot_id);
        let index = slots.len();
        for inst in members.iter().copied() {
            assigned.insert(inst, index);
        }
        slots.push((
            slot_id,
            SlotInfo {
                room_type,
                level,
                members,
            },
        ));
    }

    // 在岗干员事实 + 其房间类型下激活的技能行（每人一次）。
    let mut facts: HashMap<i64, (i64, i64, bool)> = HashMap::new();
    let mut char_ids: HashMap<i64, String> = HashMap::new();
    let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    let self_cost_elimination_fix =
        highest_per_slot && manufacture_self_cost_elimination_fix_enabled(state);
    let mut insts: Vec<i64> = assigned.keys().copied().collect();
    insts.sort_unstable();
    for inst in insts {
        let room_type = slots[assigned[&inst]].1.room_type.clone();
        let key = inst.to_string();
        let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
            continue;
        };
        let level = state
            .get_i64(&["troop", "chars", key.as_str(), "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
            .unwrap_or(0);
        let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
        // 涣散干员在宿舍仍可提供恢复。
        let dispersed = ap <= 0.0 && room_type != "DORMITORY";
        active.insert(
            inst,
            active_buffs_with_slot_selection(
                package,
                &char_id,
                level,
                phase,
                &room_type,
                dispersed,
                highest_per_slot,
            ),
        );
        facts.insert(inst, (level, phase, dispersed));
        char_ids.insert(inst, char_id);
    }

    let dorm_control = dorm_control(package, &slots, &assigned, &active, highest_per_slot);

    // 房间级修正：所有/全体干员心情消耗减免、消除心情消耗。
    let mut room_relief = vec![0.0_f64; slots.len()];
    let mut room_eliminate = vec![false; slots.len()];
    let mut room_self_cost_eliminate = vec![false; slots.len()];
    for (index, (_, info)) in slots.iter().enumerate() {
        for inst in info.members.iter().copied() {
            let Some(buffs) = active.get(&inst) else {
                continue;
            };
            for buff in buffs {
                if parse_mood_eliminate(&buff.description)
                    && !(self_cost_elimination_fix
                        && info.room_type == "MANUFACTURE"
                        && buff.buff_id.starts_with("manu_cost_all"))
                {
                    room_eliminate[index] = true;
                }
                if self_cost_elimination_fix
                    && info.room_type == "MANUFACTURE"
                    && buff.buff_id.starts_with("manu_cost_all")
                {
                    room_self_cost_eliminate[index] = true;
                }
                if let Some(points) = parse_room_wide_relief_points(&buff.description) {
                    room_relief[index] = room_relief[index].max(points);
                }
            }
        }
    }

    let activity_room_exclusion = crate::building_skills::activity_room_exclusion_enabled(state);
    let census = dorm_census(activity_room_exclusion, &slots, &char_ids, &active, highest_per_slot);
    // 全基建资源池：宿舍「资源点消费型恢复」与后面的房间生产系数/房间投影共用一次汇总。
    let room_slots: Vec<(String, String, i64, Vec<i64>)> = slots
        .iter()
        .map(|(slot_id, info)| {
            (
                slot_id.clone(),
                info.room_type.clone(),
                info.level,
                info.members.clone(),
            )
        })
        .collect();
    let resource_pool = crate::resource_points::resource_pool_from_active(
        state,
        &room_slots,
        &active,
        Some(package),
    )?;
    if highest_per_slot {
        let points = resource_pool.get("bd_b1").copied().unwrap_or(0).max(0) as f64;
        for (index, (_, info)) in slots
            .iter()
            .enumerate()
            .filter(|(_, (_, info))| info.room_type == "TRADING")
        {
            for buff in info
                .members
                .iter()
                .filter_map(|inst| active.get(inst))
                .flatten()
            {
                let desc = &buff.description;
                let mut relief = match buff_group_key(&buff.buff_id) {
                    "trade_cost" => -parse_mood_cost_points(desc).unwrap_or(0.0),
                    "trade_cost&bd2" => {
                        let Some((base, extra)) = desc.split_once("每有") else {
                            continue;
                        };
                        let Some((_, step)) =
                            parse_next_stat_tag(extra).filter(|(_, step)| *step > 0.0)
                        else {
                            continue;
                        };
                        let Some((_, rate)) = extra
                            .split_once("额外")
                            .and_then(|(_, tail)| parse_next_stat_tag(tail))
                        else {
                            continue;
                        };
                        -parse_next_stat_tag(base).map_or(0.0, |(_, value)| value)
                            - (points / step).floor() * rate
                    }
                    _ => continue,
                };
                if !relief.is_finite() {
                    relief = 0.0;
                }
                room_relief[index] = room_relief[index].max(relief);
            }
        }
    }
    let extra_recruit_slots = crate::resource_points::extra_recruit_slots(&room_slots);
    let dorm_info = dorm_bonuses(
        state, package, now, census, &resource_pool, extra_recruit_slots,
    )?;

    // 时钟接管后，同一份中枢投影也用于计算实际心情速率。
    let mut occupancy = RoomOccupancy {
        faction_roster: control_faction_roster_enabled(state),
        ..RoomOccupancy::default()
    };
    for (slot_id, info) in slots.iter() {
        let chars = info
            .members
            .iter()
            .filter_map(|inst| char_ids.get(inst).cloned())
            .collect::<Vec<_>>();
        if info.room_type == "TRAINING"
            && training_specialization_active(state, slot_id, &info.members)
        {
            occupancy.training_specialization = true;
        }
        if !chars.is_empty() {
            occupancy.slots.push((info.room_type.clone(), chars));
        }
    }
    let control_members: Vec<(i64, String)> = slots
        .iter()
        .filter(|(_, info)| info.room_type == "CONTROL")
        .flat_map(|(_, info)| info.members.iter())
        .filter_map(|inst| char_ids.get(inst).map(|char_id| (*inst, char_id.clone())))
        .collect();
    let working_count = |members: &[i64]| {
        members
            .iter()
            .filter(|inst| facts.get(inst).is_some_and(|(_, _, dispersed)| !dispersed))
            .count()
    };
    let root = package.root_record(BUILDING_TABLE, "clz_Torappu_BuildingData");
    let control_relief = root
        .and_then(|root| root.table("ControlData"))
        .and_then(|control| control.i64("BasicCostBuff"))
        .unwrap_or(-5)
        .saturating_neg()
        .saturating_mul(
            control_members
                .iter()
                .filter(|(inst, _)| facts.get(inst).is_some_and(|(_, _, dispersed)| !dispersed))
                .count() as i64,
        );
    let control_room_members: Vec<(String, Vec<i64>)> = slots
        .iter()
        .map(|(_, info)| (info.room_type.clone(), info.members.clone()))
        .collect();
    let has_amiya = control_members.iter().any(|(_, id)| id == "char_002_amiya");
    let control_training_scope = highest_per_slot && control_training_scope_enabled(state);
    let control_static_skill_scope = control_static_skill_scope_enabled(state);
    let has_reset_partner = control_members
        .iter()
        .any(|(_, id)| id == "char_4182_oblvns");
    let local_trade_threshold = control_trade_threshold_enabled(state);
    let mut control_projection = slots
        .iter()
        .find(|(_, info)| info.room_type == "CONTROL")
        .map(|(control_slot, _)| {
            (
                control_slot.as_str(),
                control_projection_from_active(
                    &control_members,
                    &active,
                    package,
                    dorm_control.global,
                    &occupancy,
                    control_training_scope,
                    activity_room_exclusion,
                    control_static_skill_scope,
                    &resource_pool,
                    highest_per_slot,
                    control_expansion_enabled(state),
                    control_faction_mood_enabled(state),
                    local_trade_threshold,
                ),
            )
        });
    if highest_per_slot || control_static_skill_scope {
        if let Some((_, projection)) = &mut control_projection {
            projection.room_products = control_room_products(
                &room_slots,
                &control_members,
                &active,
                &char_ids,
                package,
                local_trade_threshold,
                control_static_skill_scope && !highest_per_slot,
            );
        }
    }
    if let Some((control_slot, projection)) = &control_projection {
        write_control_projection(state, control_slot, projection)?;
    }

    if state.object_len(&["building", "chars"]).is_none() {
        return Ok(None);
    }
    let control = control_projection.as_ref().map(|(_, projection)| projection);
    let refresh_outputs = |state: &mut PlayerState| -> Result<(), RuleError> {
        if project_room_outputs {
            // 速度技能可能依赖刚重算的订单上限。
            crate::trading::apply_trade_limit_projection(
                state, &room_slots, &active, &char_ids, package, control,
            )?;
            crate::room_speed::write_from_active(
                state, &room_slots, &active, &resource_pool, Some(package), &char_ids, control,
            )?;
        }
        if highest_per_slot {
            crate::trading::prepare_fixed_orders(state, package, now)?;
        }
        Ok(())
    };
    let scoped_trade_mood = crate::trading::long_order_mood_enabled(state);
    if scoped_trade_mood {
        // 先锁定下一单，再据其内容计算下一段心情费率。
        refresh_outputs(state)?;
    }
    let trade_long_costs: Vec<bool> = slots.iter().map(|(slot, info)| {
        allows_long_order_cost(state, slot, &info.room_type, scoped_trade_mood)
    }).collect();
    let hire_idle_mood = crate::accrue::hire_idle_mood_enabled(state);
    // PRTS《罗德岛基建》：停止工作的设施不再消耗基础心情。
    let mut production_idle = vec![false; slots.len()];
    if crate::trading::production_idle_enabled(state) {
        for (index, (slot, info)) in slots.iter().enumerate() {
            production_idle[index] = match info.room_type.as_str() {
                "MANUFACTURE" => crate::manufacture::idle(state, package, slot, now)?,
                "TRADING" => crate::trading::idle(state, slot),
                _ => false,
            };
        }
    }
    let mut changed = 0_usize;
    let mut considered = 0_usize;
    let mut pending = Vec::new();
    if let Some(rows) = state.object_rows(&["building", "chars"]) {
        for (key, row) in rows {
            let Ok(inst) = key.parse::<i64>() else { continue };
            considered += 1;
            let stored = row.get_i64("changeScale").unwrap_or_default();
            if stored != 0 || assigned.contains_key(&inst) {
                pending.push((key.clone(), inst, stored));
            }
        }
    }
    pending.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for (key, inst, stored) in pending {
        let scale = match assigned.get(&inst) {
            None => 0,
            Some(index) => {
                let (slot_id, info) = &slots[*index];
                match info.room_type.as_str() {
                    "CONTROL" if highest_per_slot || control_static_skill_scope => {
                        let global = control_projection
                            .as_ref()
                            .and_then(|(_, projection)| {
                                projection
                                    .per_inst_ap_cost
                                    .iter()
                                    .find(|(target, _)| *target == inst)
                            })
                            .map_or(0, |(_, value)| *value);
                        let mut personal = active.get(&inst).map_or(0, |buffs| {
                            let eligible: Vec<ActiveBuff> = buffs
                                .iter()
                                .filter(|buff| {
                                    (!buff.buff_id.starts_with("control_mp_cost&bd3")
                                        || resource_pool.get("bd_mujica").copied().unwrap_or(0)
                                            >= 40)
                                        && !buff.buff_id.starts_with("control_mp_aegir1")
                                        && !buff.buff_id.starts_with("control_mp_bd&trade")
                                        && !buff.buff_id.starts_with("control_clue_cost")
                                        && !buff.buff_id.starts_with("control_mp&meet_spd")
                                        && (!buff.buff_id.starts_with("control_meeting&mp_cost")
                                            || control_members.iter().any(|(other, id)| {
                                                *other != inst
                                                    && occupancy.matches_faction(
                                                        package,
                                                        id,
                                                        FactionKind::Group,
                                                        "sargon",
                                                    )
                                            }))
                                })
                                .cloned()
                                .collect();
                            -points_to_scale(skill_mood_cost(&eligible))
                        });
                        if let Some(buffs) = active.get(&inst) {
                            for buff in buffs
                                .iter()
                                .filter(|buff| buff.buff_id.starts_with("control_mp_bd&trade"))
                            {
                                let desc = &buff.description;
                                if let Some(step) = desc
                                    .split_once("每有")
                                    .and_then(|(_, tail)| parse_vup_values(tail).first().copied())
                                    .filter(|step| *step > 0.0)
                                {
                                    let points =
                                        resource_pool.get("bd_mujica").copied().unwrap_or(0).max(0)
                                            as f64;
                                    personal -= points_to_scale(
                                        (points / step).floor()
                                            * parse_mood_cost_points(desc).unwrap_or(0.0),
                                    );
                                }
                            }
                        }
                        let name = char_ids
                            .get(&inst)
                            .and_then(|id| character_name(package, id));
                        for (other, _) in control_members.iter().filter(|(other, _)| *other != inst)
                        {
                            for buff in active.get(other).into_iter().flatten() {
                                let desc = &buff.description;
                                if buff.buff_id.starts_with("control_mp&meet_spd")
                                    && keyword_text(desc).is_some_and(|target| Some(target) == name)
                                {
                                    personal -= points_to_scale(
                                        parse_mood_cost_points(desc).unwrap_or(0.0),
                                    );
                                } else if buff.buff_id.starts_with("control_dorm_rec2") {
                                    if let Some((_, clause)) = desc.split_once("；当与") {
                                        if keyword_text(clause)
                                            .is_some_and(|target| Some(target) == name)
                                        {
                                            personal += points_to_scale(
                                                parse_vup_values(clause)
                                                    .first()
                                                    .copied()
                                                    .unwrap_or(0.0),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(rate) = control_aegir_personal_rate(
                            state,
                            package,
                            &control_room_members,
                            &char_ids,
                            inst,
                            &active,
                        ) {
                            personal += points_to_scale(rate);
                        }
                        let is_sui = char_ids.get(&inst).is_some_and(|id| {
                            char_in_faction(package, id, FactionKind::Group, "sui")
                        });
                        let facility_reset = is_sui
                            && control_members.iter().any(|(holder, _)| {
                                active.get(holder).is_some_and(|buffs| {
                                    buffs.iter().any(|buff| {
                                        buff.buff_id.starts_with("control_facCostReset")
                                    })
                                })
                            });
                        if facility_reset && personal < 0 {
                            personal = 0;
                        }
                        if has_amiya {
                            let double = control_members
                                .iter()
                                .filter_map(|(holder, _)| {
                                    active
                                        .get(holder)
                                        .into_iter()
                                        .flatten()
                                        .filter(|buff| {
                                            buff.buff_id.starts_with("control_mp_cost_double")
                                        })
                                        .filter_map(|buff| {
                                            parse_vup_values(&buff.description).first().copied()
                                        })
                                        .max_by(f64::total_cmp)
                                })
                                .max_by(f64::total_cmp);
                            let is_double_target =
                                char_ids.get(&inst).is_some_and(|id| id == "char_002_amiya");
                            let owns_double = active.get(&inst).is_some_and(|buffs| {
                                buffs
                                    .iter()
                                    .any(|b| b.buff_id.starts_with("control_mp_cost_double"))
                            });
                            if let Some(double) = double.filter(|_| is_double_target || owns_double)
                            {
                                personal += points_to_scale(double);
                            }
                        }
                        if has_reset_partner
                            && active.get(&inst).is_some_and(|buffs| {
                                buffs
                                    .iter()
                                    .any(|buff| buff.buff_id.starts_with("control_mp_cost_reset"))
                            })
                        {
                            personal = personal.max(0);
                        }
                        -STANDARD_WORK_COST + control_relief + global + personal
                            - control_room_mood_penalty(&control_members, &active, inst)
                    }
                    "RECYCLE" if crate::recycle::working(state, package, slot_id, now) => {
                        -STANDARD_WORK_COST + control_relief
                            - active
                                .get(&inst)
                                .map_or(0, |buffs| points_to_scale(skill_mood_cost(buffs)))
                    }
                    "TRAINING" if highest_per_slot => active.get(&inst).map_or(0, |buffs| {
                        let cost = crate::room_speed::training_mood_cost(
                            state,
                            package,
                            slot_id,
                            &info.members,
                            inst,
                            buffs,
                        );
                        if cost == 0.0 {
                            0
                        } else {
                            -points_to_scale(cost) + control_relief
                        }
                    }),
                    "DORMITORY" => dorm_scale(
                        state, package, &slots[*index], inst, &char_ids,
                        dorm_info.get(slot_id), &dorm_control,
                    ),
                    "WORKSHOP" if highest_per_slot => 0,
                    "MANUFACTURE" | "TRADING" if production_idle[*index] => 0,
                    "HIRE" if hire_idle_mood && crate::accrue::hire_stock_full(state, package, slot_id) => 0,
                    room_type if work_consumes(room_type) => {
                        if room_eliminate[*index] {
                            0
                        } else {
                            let mut scale = if highest_per_slot {
                                -STANDARD_WORK_COST + control_relief
                            } else {
                                WORK_BASE_SCALE
                            };
                            if matches!(room_type, "MANUFACTURE" | "TRADING") {
                                let room_relief = if highest_per_slot {
                                    let field = if room_type == "MANUFACTURE" {
                                        "ManufactManpowerCostByNum"
                                    } else {
                                        "TradingManpowerCostByNum"
                                    };
                                    let count = working_count(&info.members);
                                    root.and_then(|root| root.list(field))
                                        .and_then(|list| {
                                            list.i64(count.min(list.len().saturating_sub(1)))
                                        })
                                        .map(i64::saturating_neg)
                                        .unwrap_or_else(|| headcount_relief(count))
                                } else {
                                    headcount_relief(info.members.len())
                                };
                                scale += room_relief;
                            }
                            scale += points_to_scale(room_relief[*index]);
                            if let Some((_, projection)) =
                                control_projection.as_ref().filter(|_| highest_per_slot)
                            {
                                let control_room = match room_type {
                                    "POWER" => "power",
                                    "MANUFACTURE" => "manufacture",
                                    "TRADING" => "trading",
                                    "HIRE" => "hire",
                                    "MEETING" => "meeting",
                                    _ => "",
                                };
                                scale += projection
                                    .room_ap_costs
                                    .iter()
                                    .find(|(name, _)| *name == control_room)
                                    .map(|(_, value)| *value)
                                    .unwrap_or(0);
                            }
                            if let Some(buffs) = active.get(&inst) {
                                if highest_per_slot {
                                    let formula = (room_type == "MANUFACTURE")
                                        .then(|| {
                                            state
                                                .get_str(&[
                                                    "building",
                                                    "rooms",
                                                    room_type,
                                                    slot_id,
                                                    "formulaId",
                                                ])
                                                .and_then(|id| {
                                                    crate::room_speed::formula_buff_type(
                                                        package, &id,
                                                    )
                                                })
                                        })
                                        .flatten();
                                    let room_workers = working_count(&info.members);
                                    scale -= points_to_scale(skill_mood_cost(buffs.iter().filter(
                                        |buff| {
                                            if room_type == "MANUFACTURE"
                                                && room_self_cost_eliminate[*index]
                                            {
                                                return false;
                                            }
                                            let family = buff_group_key(&buff.buff_id);
                                            if room_type == "MANUFACTURE"
                                                && !crate::room_speed::buff_targets_match(
                                                    &buff.targets,
                                                    formula.as_deref(),
                                                )
                                            {
                                                return false;
                                            }
                                            if room_type == "TRADING"
                                                && (matches!(family, "trade_cost" | "trade_cost&bd2")
                                                    || (family == "trade_ord_long" && !trade_long_costs[*index]))
                                            {
                                                return false;
                                            }
                                            if room_type == "MEETING" {
                                                let desc = buff.description.as_str();
                                                if desc.contains("只有自身处于工作状态")
                                                    && room_workers != 1
                                                    || desc
                                                        .contains("与其他干员进驻会客室一起工作时")
                                                        && room_workers < 2
                                                {
                                                    return false;
                                                }
                                                if family == "meet_spd&bd" && desc.contains("当与")
                                                {
                                                    return keyword_text(desc).is_some_and(
                                                        |name| {
                                                            info.members
                                                                .iter()
                                                                .filter(|other| **other != inst)
                                                                .filter(|other| {
                                                                    facts.get(other).is_some_and(
                                                                        |(_, _, dispersed)| {
                                                                            !dispersed
                                                                        },
                                                                    )
                                                                })
                                                                .filter_map(|other| {
                                                                    char_ids.get(other)
                                                                })
                                                                .any(|id| {
                                                                    character_name(package, id) == Some(name)
                                                                })
                                                        },
                                                    );
                                                }
                                                if family == "meet_spd&sami"
                                                    && desc.contains("一起工作时")
                                                {
                                                    return info
                                                        .members
                                                        .iter()
                                                        .filter(|other| **other != inst)
                                                        .filter(|other| {
                                                            facts.get(other).is_some_and(
                                                                |(_, _, dispersed)| !dispersed,
                                                            )
                                                        })
                                                        .filter_map(|other| char_ids.get(other))
                                                        .any(|id| {
                                                            matches_described_faction(
                                                                package, id, desc,
                                                            )
                                                        });
                                                }
                                            }
                                            if family == "hire_spd_cost&clue"
                                                && buff.description.contains("每个招募位")
                                            {
                                                return false;
                                            }
                                            if room_type == "TRADING"
                                                && matches!(
                                                    family,
                                                    "trade_ord_spd&cost_P"
                                                        | "trade_ord_limit&cost_P"
                                                )
                                            {
                                                return keyword_text(&buff.description)
                                                    .is_some_and(|partner| {
                                                        info.members
                                                            .iter()
                                                            .filter(|other| **other != inst)
                                                            .filter_map(|other| char_ids.get(other))
                                                            .any(|id| {
                                                                character_name(package, id) == Some(partner)
                                                            })
                                                    });
                                            }
                                            true
                                        },
                                    )));
                                    if room_type == "HIRE" {
                                        let office_relief = buffs
                                            .iter()
                                            .filter(|buff| {
                                                buff.buff_id.starts_with("hire_spd_cost&clue")
                                                    && buff.description.contains("每个招募位")
                                            })
                                            .filter_map(|buff| {
                                                parse_mood_cost_points(&buff.description)
                                            })
                                            .min_by(f64::total_cmp)
                                            .unwrap_or(0.0);
                                        scale -= points_to_scale(
                                            office_relief * extra_recruit_slots as f64,
                                        );
                                    }
                                } else {
                                    scale -= points_to_scale(skill_mood_cost(buffs));
                                }
                            }
                            scale
                        }
                    }
                    _ => 0,
                }
            }
        };
        if stored != scale {
            state
                .set_i64(&["building", "chars", &key, "changeScale"], scale)
                .map_err(|err| RuleError::internal(err.to_string()))?;
            changed += 1;
        }
    }
    for (slot_id, dorm) in dorm_info.iter() {
        write_dorm_projection(state, slot_id.as_str(), dorm, dorm_control.global)?;
    }
    crate::workshop::apply_workshop_projection(state, package)?;

    let recycle_cost_projection = crate::recycle::mood_cost_projection_enabled(state);
    let cost_slots: Vec<(String, String, Vec<i64>)> = slots
        .iter()
        .filter(|(_, info)| {
            is_cost_room(&info.room_type)
                && (info.room_type != "RECYCLE" || recycle_cost_projection)
        })
        .map(|(slot_id, info)| {
            (
                slot_id.clone(),
                info.room_type.clone(),
                info.members.clone(),
            )
        })
        .collect();
    write_room_ap_cost(state, &cost_slots, &active, Some(package))?;

    if !scoped_trade_mood {
        refresh_outputs(state)?;
    }
    Ok(Some(MoodProjection {
        outcome: MoodOutcome { changed, considered },
        active,
        room_slots,
        highest_per_slot,
    }))
}

/// 同组取已解锁最高档的心情消耗（点/小时，正数 = 消耗增加）。
fn skill_mood_cost<'a>(active: impl IntoIterator<Item = &'a ActiveBuff>) -> f64 {
    let mut best: HashMap<&str, (f64, i64, i64)> = HashMap::new();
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

/// 点/小时 → raw AP/秒（×100），四舍五入。
pub fn points_to_scale(points: f64) -> i64 {
    (points * 100.0).round() as i64
}

fn write_i64_if_changed(
    state: &mut PlayerState,
    path: &[&str],
    value: i64,
) -> Result<(), RuleError> {
    if state.get_i64(path) == Some(value) {
        return Ok(());
    }
    state
        .set_i64(path, value)
        .map(|_| ())
        .map_err(|err| RuleError::internal(err.to_string()))
}

/// 工作房档位为基础消耗加人数、房间减免，再扣自身技能消耗。训练室按专精单独结算。
/// 缺少内容包时跳过，避免用基础值覆盖技能修正。换班时每名在岗干员只解析一次技能。
pub fn recompute_char_scales_at(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<MoodOutcome, RuleError> {
    recompute_char_scales_inner(state, package, now, true)
}

/// 贸易方案手动设置的库存上限不能被自动房间投影覆盖。
pub fn refresh_trade_solution_mood(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<MoodOutcome, RuleError> {
    recompute_char_scales_inner(state, Some(package), now, false)
}

fn recompute_char_scales_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    project_room_outputs: bool,
) -> Result<MoodOutcome, RuleError> {
    let Some(package) = package else {
        return Ok(MoodOutcome::default());
    };
    crate::specialization::reconcile_training_staffing(state, package)?;
    let Some(MoodProjection { outcome, active, room_slots, highest_per_slot }) =
        project_mood(state, package, now, project_room_outputs)?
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
    // 训练 speed 是独立叶子，随房间 speed（含中枢训练加成）变化时同步刷新。
    crate::specialization::refresh_training_speeds(state, now)?;

    // 资源点房间投影（官方线格式把技能产出落在持有者所在房间的 buff.point）。
    crate::resource_points::write_from_active(state, &room_slots, &active, Some(package))?;
    crate::clue::tendency::reconcile(state, &room_slots, &active, now)?;

    Ok(outcome)
}
