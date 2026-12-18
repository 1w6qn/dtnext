//! 房间 speed（发电站 laborSpeed）含各干员同组最高加成之和、基础值和中枢加成。
//! 官服贸易站 slot_14 为 0.90 + 3 × 0.01，训练室 slot_13 为 0.60 + 0.05。
//! 制造、贸易按在岗人数累加 BasicSpeedBuff，发电、人力和训练有在岗者时只加一次。
//!
//! 设施计数加成单列于 sSpeed，也计入 speed，其他干员生产力归零时仍保留。
//! 官服制造站 slot_5 的三间发电站贡献 0.75，总速率加成为 0.78。
//! variable2 以固定效率为分母，排除自身和计数乘算，依赖订单上限的技能须等 limit 确定。
//! 无法求值的条件技能保留整间房的原值，避免以部分结果覆盖导入数据。
use std::collections::{HashMap, HashSet};

use dtnext_rules_core::character::{
    CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER,
};
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use serde_json::Value;

use dtnext_data::Package;
use dtnext_state::PlayerState;

use super::skill_text::{
    character_name, first_signed_number, keyword_after, keyword_texts, number_after, room_has_name,
    term_member_names,
};
use crate::building_skills::{
    active_buffs_with_slot_selection, buff_group_key, ActiveBuff,
};
use crate::mood::{
    parse_percent_values, read_building_ap, MAX_AP,
};
use crate::RuleError;

mod ceiling;
mod mixed_manufacture;
pub use mixed_manufacture::MixedManufactureRate;
mod trade_ceiling;
pub use trade_ceiling::{conditioned_trade_opening_base, trade_opening_base_with_required_center};
pub(crate) use trade_ceiling::{long_order_rate_bound, TradeRates};
pub use ceiling::{conditioned_manufacture_opening_base, manufacture_speed_ceiling, GoldCrewBound, ManufactureSpeedCeiling};

const TRADE_PARTNER_PRESENCE: &[&str] = &["building", "tradePartnerPresence"];
const TRADE_GOLD_LINE_GLOBAL: &[&str] = &["building", "tradeGoldLineGlobalAt"];
const MULTI_RESOURCE_SPEED: &[&str] = &["building", "multiResourceSpeedSince"];
const MANUFACTURE_TRADE_GOLD_SCOPE: &[&str] = &["building", "manufactureTradeGoldScopeSince"];
const MANUFACTURE_FORMULA_SPEED_SCOPE: &[&str] = &["building", "manufactureFormulaSpeedScopeSince"];

pub fn multi_resource_speed_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, MULTI_RESOURCE_SPEED).is_some()
}

pub fn enable_multi_resource_speed(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !multi_resource_speed_enabled(state) {
        crate::ext::ext_set_i64(state, MULTI_RESOURCE_SPEED, now)?;
    }
    Ok(())
}

pub fn manufacture_trade_gold_scope_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, MANUFACTURE_TRADE_GOLD_SCOPE).is_some()
}

pub fn enable_manufacture_trade_gold_scope(
    state: &mut PlayerState,
    now: i64,
) -> Result<(), RuleError> {
    if !manufacture_trade_gold_scope_enabled(state) {
        crate::ext::ext_set_i64(state, MANUFACTURE_TRADE_GOLD_SCOPE, now)?;
    }
    Ok(())
}

pub fn manufacture_formula_speed_scope_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, MANUFACTURE_FORMULA_SPEED_SCOPE).is_some()
}

pub fn enable_manufacture_formula_speed_scope(
    state: &mut PlayerState,
    now: i64,
) -> Result<(), RuleError> {
    if !manufacture_formula_speed_scope_enabled(state) {
        crate::ext::ext_set_i64(state, MANUFACTURE_FORMULA_SPEED_SCOPE, now)?;
    }
    Ok(())
}

/// Content-package line providers share across trade stations from payload version 28;
/// the source station does not consume its own generated lines.
pub fn trade_gold_line_global_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, TRADE_GOLD_LINE_GLOBAL).is_some()
}

pub fn enable_trade_gold_line_global(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !trade_gold_line_global_enabled(state) {
        crate::ext::ext_set_i64(state, TRADE_GOLD_LINE_GLOBAL, now)?;
    }
    Ok(())
}

pub fn trade_partner_presence_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, TRADE_PARTNER_PRESENCE).is_some()
}

pub fn enable_trade_partner_presence(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, TRADE_PARTNER_PRESENCE, now)?;
    Ok(())
}

/// 依次配置房间、速度字段、技能前缀、BasicSpeedBuff 缺省值和是否按人数累加。
/// 制造站包含配方专属生产力，官服 slot_25 的 0.78 含贵金属加成 0.30。
const ROOM_SPEEDS: [(&str, &str, &[&str], f64, bool); 5] = [
    (
        "MANUFACTURE",
        "speed",
        &[
            "manu_prod_spd",
            "manu_formula_spd",
            "manu_prod_bd",
            "manu_prod_cost_min",
            "manu_skill_spd1",
            "manu_token_prod_spd",
        ],
        0.01,
        true,
    ),
    (
        "TRADING",
        "speed",
        &[
            "trade_ord_spd",
            "trade_ord_line",
            "trade_ord_closure",
            "trade_ord_par&per",
            "trade_ord_vodfox",
            "trade_ord_limit_count",
            "trade_ord_limit_diff",
        ],
        0.01,
        true,
    ),
    (
        "POWER",
        "laborSpeed",
        &["power_rec_spd", "power_rec_rhine", "power_rec_drone"],
        0.05,
        false,
    ),
    ("HIRE", "speed", &["hire_spd"], 0.05, false),
    ("TRAINING", "speed", &["train_spd"], 0.05, false),
];

/// 房间类型 -> building_data 里的房间 bean 字段名。
fn room_bean(room: &str) -> Option<&'static str> {
    Some(match room {
        "MANUFACTURE" => "ManufactData",
        "TRADING" => "TradingData",
        "POWER" => "PowerData",
        "HIRE" => "HireData",
        "TRAINING" => "TrainingData",
        _ => return None,
    })
}

/// 读内容包 building_data.<Room>Data.BasicSpeedBuff（每名/每间的基础效率）。
fn basic_speed_buff(package: &Package, room: &str) -> Option<f64> {
    use crate::trading::BUILDING_TABLE;
    use dtnext_rules_core::tables::BUILDING_ROOT_CLASS;
    let root = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)?;
    let bean = room_bean(room)?;
    root.table(bean)?.f32("BasicSpeedBuff").map(f64::from)
}

/// 判定「计数型/条件型」描述：百分比依赖房间数/生产线/干员数/等级/资源点。
fn count_based(description: &str) -> bool {
    if !description.contains("每") {
        return false;
    }
    ["间", "条", "名", "个", "级", "点"]
        .iter()
        .any(|needle| description.contains(needle))
}

/// 资源点消费：汇总描述中的固定百分比与每个 `每 N 点/个/瓶 <$cc.bd_x> … +M%` 子句。
///
/// 与参考实现 `resource-points.ts#resourcePointScaledBonus` 同口径：步长可写成 `<@cc.vup>N</>` 或裸数字，
/// 单位（点/个/瓶/层）可省略，百分比取资源标签后的当前子句。一个技能允许多个独立资源池条件。
fn resource_scaled_bonus_legacy(
    description: &str,
    pool: &HashMap<String, i64>,
) -> Option<f64> {
    let start = description.find('每')?;
    let mut rest = &description[start + '每'.len_utf8()..];
    rest = rest.strip_prefix("有").unwrap_or(rest);
    rest = rest.trim_start();
    let (step, after_step) = if let Some(after) = rest.strip_prefix("<@cc.vup>") {
        let end = after.find("</>")?;
        let step = after[..end].trim().parse::<f64>().ok()?;
        (step, &after[end + "</>".len()..])
    } else {
        let digits: String = rest
            .chars()
            .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
            .collect();
        if digits.is_empty() {
            return None;
        }
        (digits.parse::<f64>().ok()?, &rest[digits.len()..])
    };
    if step <= 0.0 {
        return None;
    }
    let tag_pos = after_step.find("<$cc.bd_")?;
    let tag_start = tag_pos + "<$cc.".len();
    let tag_close = after_step[tag_start..].find('>')? + tag_start;
    let tag = &after_step[tag_start..tag_close];
    let tail: String = after_step[tag_close..].chars().take(40).collect();
    let percent = parse_percent_values(&tail).into_iter().next()?;
    let points = pool.get(tag).copied().unwrap_or(0).max(0) as f64;
    Some((points / step).floor() * percent)
}

fn resource_scaled_bonus_all(description: &str, pool: &HashMap<String, i64>) -> Option<f64> {
    let clauses: Vec<_> = description.match_indices('每').map(|(index, _)| index).collect();
    let first = *clauses.first()?;
    let mut bonus = percent_before(description, first);
    let mut matched = false;
    for (index, start) in clauses.iter().copied().enumerate() {
        let end = clauses.get(index + 1).copied().unwrap_or(description.len());
        let clause = &description[start..end];
        let rest = clause.strip_prefix('每')?.strip_prefix("有").unwrap_or(
            clause.strip_prefix('每')?,
        );
        let rest = rest.trim_start();
        let (step, after_step) = if let Some(after) = rest.strip_prefix("<@cc.vup>") {
            let close = after.find("</>")?;
            (after[..close].trim().parse::<f64>().ok()?, &after[close + "</>".len()..])
        } else {
            let digits: String = rest
                .chars()
                .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
                .collect();
            if digits.is_empty() {
                continue;
            }
            (digits.parse::<f64>().ok()?, &rest[digits.len()..])
        };
        if step <= 0.0 {
            continue;
        }
        let Some(tag_pos) = after_step.find("<$cc.bd_") else {
            continue;
        };
        let tag_start = tag_pos + "<$cc.".len();
        let Some(tag_end) = after_step[tag_start..].find('>') else {
            continue;
        };
        let tag_close = tag_start + tag_end;
        let tag = &after_step[tag_start..tag_close];
        let Some(percent) = parse_percent_values(&after_step[tag_close + 1..])
            .into_iter()
            .next()
        else {
            continue;
        };
        matched = true;
        let points = pool.get(tag).copied().unwrap_or(0).max(0) as f64;
        bonus += (points / step).floor() * percent;
    }
    matched.then_some(bonus)
}

/// 计数型技能的取值：返回 `None` 表示本族无法求值（整间跳过）。
fn count_scaled_value(
    description: &str,
    pool: &HashMap<String, i64>,
    dorm_level_total: i64,
    gold_lines: Option<i64>,
    extra_recruit_slots: i64,
    multi_resource_speed: bool,
) -> Option<f64> {
    if description.contains("每间宿舍每级") {
        let percent = parse_percent_values(description).into_iter().next()?;
        return Some(percent * dorm_level_total as f64);
    }
    if description.contains("赤金生产线") {
        // 不知道产线数就不猜：整间跳过，保留官方值。
        return Some(gold_line_value(description, gold_lines?));
    }
    if let Some(anchor) = description.find("每个招募位") {
        // 办公室等级就是「不含初始位」的额外招募位数。`hire_spd&clue` 的首个百分比是
        // 基础联络速度（每招募位的线索速度在第二个百分比）；`hire_spd_cost&extra` 则只有
        // 每招募位百分比。按百分比与「每个招募位」的先后顺序区分，避免把两者相加。
        if let Some(base) = parse_percent_values(&description[..anchor]).last() {
            return Some(*base);
        }
        let per = parse_percent_values(&description[anchor..])
            .into_iter()
            .next()?;
        return Some(per * extra_recruit_slots.max(0) as f64);
    }
    if multi_resource_speed {
        resource_scaled_bonus_all(description, pool)
    } else {
        resource_scaled_bonus_legacy(description, pool)
    }
}

/// 从 `building.roomSlots` 读 (槽位, 房间类型, 等级, 在岗实例) 列表。
pub(crate) fn room_slots_of(state: &mut PlayerState) -> Vec<(String, String, i64, Vec<i64>)> {
    let Some(slot_ids) = state.object_keys(&["building", "roomSlots"]) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(slot_ids.len());
    for slot in slot_ids {
        let Some(room_type) = state.get_str(&["building", "roomSlots", &slot, "roomId"]) else {
            continue;
        };
        let level = state
            .get_i64(&["building", "roomSlots", &slot, "level"])
            .unwrap_or(1);
        let members = state
            .get(&["building", "roomSlots", &slot, "charInstIds"])
            .and_then(|value| {
                value.as_array().map(|list| {
                    list.iter()
                        .filter_map(|item| item.as_i64())
                        .filter(|inst| *inst > 0)
                        .collect::<Vec<i64>>()
                })
            })
            .unwrap_or_default();
        out.push((slot, room_type, level, members));
    }
    out
}

/// 全宿舍等级和（`每间宿舍每级 +M%` 口径；官方对空宿舍也计等级）。
fn dorm_level_total(slots: &[(String, String, i64, Vec<i64>)]) -> i64 {
    slots
        .iter()
        .filter(|(_, room_type, _, _)| room_type == "DORMITORY")
        .map(|(_, _, level, _)| *level)
        .sum()
}


/// `idx` 之前最后一个带 `%` 的数值（小数）；描述里常写成「基础 +5%，每…额外 +15%」。
fn percent_before(description: &str, idx: usize) -> f64 {
    parse_percent_values(&description[..idx])
        .last()
        .copied()
        .unwrap_or(0.0)
}

/// `idx` 之后第一个带 `%` 的数值（小数）。
fn percent_after(description: &str, idx: usize) -> Option<f64> {
    parse_percent_values(&description[idx..]).into_iter().next()
}

/// 从已识别的加成句段读取紧邻的数值，不跨到其他效果取数。
fn vup_value(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix("<@cc.vup>")?.split_once("</>")
}

fn positive_percent(value: &str) -> Option<f64> {
    let value = value.strip_suffix('%')?.parse::<f64>().ok()?;
    (value.is_finite() && value > 0.0).then_some(value / 100.0)
}

fn training_room_speed_value(description: &str, level: i64) -> Option<f64> {
    let rest = description.strip_prefix("进驻制造站时，")?;
    let rest = rest
        .strip_prefix("训练室每级为当前制造站")
        .or_else(|| rest.strip_prefix("训练室等级每级为当前制造站"))?;
    let (per, rest) = vup_value(rest)?;
    let (cap, "") = vup_value(rest.strip_prefix("生产力，最多")?)? else {
        return None;
    };
    Some((positive_percent(per)? * level as f64).min(positive_percent(cap)?))
}

/// 赤金生产线族的取值：`基础 + M% × floor(生产线数 / K)`。
///
/// 产线提供者（描述含「额外提供 N 条」，如绮良）只计固定加成部分：官方下发的 speed 不把
/// 提供者自己加出来的产线反馈进计数（真实存档 slot_6 的 0.48 = 4 条口径，而非 6 条）。
fn gold_line_value(description: &str, gold_lines: i64) -> f64 {
    let Some(anchor) = description.find("赤金生产线") else {
        return 0.0;
    };
    let before = percent_before(description, anchor);
    if description.contains("额外提供") {
        return before;
    }
    let Some(percent) = percent_after(description, anchor) else {
        // 纯提供者（「每 N 名…提供 K 条」）不直接加生产效率。
        return before;
    };
    let step = number_after(description, "每有").unwrap_or(1).max(1) as i64;
    before + percent * ((gold_lines / step) as f64)
}

fn gold_line_provider_value(description: &str, gold_lines: i64) -> i64 {
    let step = number_after(description, "每有").unwrap_or(0);
    let extra = number_after(description, "额外提供").unwrap_or(0);
    if step <= 0 || extra <= 0 {
        return 0;
    }
    (gold_lines.max(0) / step).saturating_mul(extra)
}

/// 制造配方 → 配方类型（`BuffType`，如 `M_GOLD` = 赤金）。
pub(crate) fn formula_buff_type(package: &Package, formula_id: &str) -> Option<String> {
    package
        .record(dtnext_rules_core::tables::BUILDING_TABLE, "ManufactFormulas", formula_id)
        .and_then(|record| record.str("BuffType").map(str::to_string))
}

/// 正在生产赤金的制造站数（官方「赤金生产线」的基础口径）。
fn gold_line_base(
    state: &mut PlayerState,
    package: &Package,
    slots: &[(String, String, i64, Vec<i64>)],
) -> i64 {
    let mut lines = 0;
    for (slot, room_type, _, _) in slots {
        if room_type != "MANUFACTURE" {
            continue;
        }
        let Some(formula_id) =
            state.get_str(&["building", "rooms", "MANUFACTURE", slot, "formulaId"])
        else {
            continue;
        };
        if formula_buff_type(package, &formula_id).as_deref() == Some("M_GOLD") {
            lines += 1;
        }
    }
    lines
}

/// 基建内在岗（`building.roomSlots` 的干员）里属于该术语名单的人数。
fn stationed_term_count_scoped(
    slots: &[(String, String, i64, Vec<i64>)],
    char_ids: &HashMap<i64, String>,
    package: &Package,
    term_id: &str,
    exclude_activity_room: bool,
) -> i64 {
    if !exclude_activity_room {
        return term_count(char_ids.values(), package, term_id);
    }
    let mut seen = HashSet::new();
    let stationed = slots
        .iter()
        .filter(|(_, room, _, _)| room != "PRIVATE")
        .flat_map(|(_, _, _, members)| members)
        .filter(|inst| seen.insert(**inst))
        .filter_map(|inst| char_ids.get(inst));
    term_count(stationed, package, term_id)
}

/// 房间内条件技能需要的成员上下文。
struct RoomMemberContext<'a> {
    room_chars: &'a [String],
    mood_by_member: &'a HashMap<i64, f64>,
    working_room_chars: &'a [String],
    stationed: &'a HashMap<i64, String>,
    slots: &'a [(String, String, i64, Vec<i64>)],
    package: &'a Package,
    elapsed: bool,
    activity_room_exclusion: bool,
    multi_resource_speed: bool,
    manufacture_trade_gold_scope: bool,
    manufacture_formula_speed_scope: bool,
    trade_partner_presence: bool,
    manufacture_partner_presence: bool,
    meeting_level_sum: i64,
    training_room_level: Option<i64>,
    formula_type_count: i64,
    /// 当前制造配方的未加速 CostPoint（内容包秒）。
    formula_work_seconds: Option<i64>,
    /// 当前制造站配方类型（`M_GOLD` 等）；用于 variable2 的 targets 过滤。
    formula_type: Option<&'a str>,
    /// 无人机上限（`building.status.labor.maxValue`），供每 10 架 +1% 充能消费。
    labor_capacity: i64,
    /// 当前房间在岗实例与已解析技能，供技能类别术语计数。
    room_members: &'a [i64],
    active: &'a HashMap<i64, Vec<ActiveBuff>>,
    /// elapsed 模式训练室的训练目标。
    training_target: Option<TrainingTarget>,
    training_helpers: &'a HashSet<i64>,
}

struct TrainingTarget {
    profession: Option<String>,
    branch: Option<String>,
    specialization_level: Option<i64>,
}

fn training_target(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    members: &[i64],
) -> Option<TrainingTarget> {
    let trainee = state
        .get_i64(&[
            "building",
            "rooms",
            "TRAINING",
            slot,
            "trainee",
            "charInstId",
        ])
        .filter(|inst| members.contains(inst))?;
    let char = dtnext_rules_core::character::char_object(state, trainee)?;
    let (char_id, _, profile) = dtnext_rules_core::character::active_profile(&char)?;
    let record = package
        .record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, &char_id)
        .or_else(|| package.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id));
    let profession = crate::specialization::char_profession(
        package, &char_id, crate::building_skills::skill_data_fixes_enabled(state),
    );
    let branch = record
        .and_then(|record| record.str("SubProfessionId"))
        .and_then(|id| sub_profession_name(package, id));
    let specialization_level = state
        .get_i64(&[
            "building",
            "rooms",
            "TRAINING",
            slot,
            "trainee",
            "targetSkill",
        ])
        .and_then(|skill| usize::try_from(skill).ok())
        .and_then(|skill| profile.get("skills")?.as_array()?.get(skill))
        .and_then(|skill| skill.get("specializeLevel")?.as_i64())
        .filter(|level| (0..3).contains(level))
        .map(|level| level + 1);
    Some(TrainingTarget {
        profession,
        branch,
        specialization_level,
    })
}

fn training_assistant(state: &mut PlayerState, slot: &str, members: &[i64]) -> Option<i64> {
    let trainer = state
        .get_i64(&[
            "building",
            "rooms",
            "TRAINING",
            slot,
            "trainer",
            "charInstId",
        ])
        .filter(|inst| *inst > 0)?;
    let trainee = state.get_i64(&[
        "building",
        "rooms",
        "TRAINING",
        slot,
        "trainee",
        "charInstId",
    ]);
    (members.contains(&trainer) && trainee != Some(trainer)).then_some(trainer)
}

pub(crate) fn training_mood_cost(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    members: &[i64],
    inst: i64,
    buffs: &[ActiveBuff],
) -> f64 {
    if training_assistant(state, slot, members) != Some(inst)
        || state.get_i64(&["building", "rooms", "TRAINING", slot, "trainee", "state"]) != Some(1)
    {
        return 0.0;
    }
    let Some(target) = training_target(state, package, slot, members) else {
        return 1.0;
    };
    1.0 + buffs
        .iter()
        .filter_map(|buff| {
            let desc = &buff.description;
            if !buff.targets.is_empty()
                && !target
                    .profession
                    .as_ref()
                    .is_some_and(|profession| buff.targets.contains(profession))
            {
                return None;
            }
            if buff.buff_id.starts_with("train_cost&profession")
                && number_after(desc, "专精技能至") != target.specialization_level
            {
                return None;
            }
            crate::mood::parse_mood_cost_points(desc)
        })
        .sum::<f64>()
}

fn sub_profession_name(package: &Package, sub_profession_id: &str) -> Option<String> {
    package
        .record(UNIEQUIP_TABLE, "SubProfDict", sub_profession_id)?
        .str("SubProfessionName")
        .map(str::to_string)
}

fn training_base_roster_value(description: &str, context: &RoomMemberContext<'_>) -> Option<f64> {
    let term = description_term_id(description)?;
    let names = term_member_names(context.package, &term);
    if names.is_empty() {
        return None;
    }
    let per_member = training_percent(description, "专精技能训练速度")?;
    let cap = number_after(description, "最多生效")?;
    // 副手任命不算进驻；同一干员也在有效设施里排班时，只按该工位计一次。
    let mut seen = HashSet::new();
    let mut count = 0;
    for (_, room, level, members) in context.slots {
        if *level <= 0 || room == "PRIVATE" || room.is_empty() || room == "NONE" {
            continue;
        }
        for inst in members.iter().filter(|&&inst| seen.insert(inst)) {
            let char_id = context.stationed.get(inst)?;
            let name = character_name(context.package, char_id)?;
            count += i64::from(names.iter().any(|member| member == name));
        }
    }
    Some(per_member * count.min(cap) as f64)
}

fn training_percent(text: &str, anchor: &str) -> Option<f64> {
    let (value, _) = vup_value(text.split_once(anchor)?.1)?;
    positive_percent(value)
}

fn training_speed_value(
    buff: &ActiveBuff,
    context: &RoomMemberContext<'_>,
    pool: &HashMap<String, i64>,
) -> Option<f64> {
    let target = context.training_target.as_ref()?;
    if !buff.targets.is_empty() {
        let profession = target.profession.as_deref()?;
        if !buff.targets.iter().any(|candidate| candidate == profession) {
            return Some(0.0);
        }
    }
    let description = buff.description.as_str();
    if description.contains("随机") || description.contains("概率") {
        return None;
    }
    let group = buff_group_key(&buff.buff_id);
    match group {
        "train_spd_tag" | "train_spd_power" | "train_spd_power_down" => {
            return training_base_roster_value(description, context);
        }
        "train_spd_bd" => {
            return resource_scaled_bonus_legacy(
                &description[description.find("每<@cc.vup>")?..],
                pool,
            )
        }
        "train_spd"
        | "train_spd&profession"
        | "train_spd&profession1"
        | "train_spd&profession2"
        | "train_spd&profession3"
        | "train_spd_doubleProf"
        | "train_spd_doubleProf2"
        | "train_spd_doubleProf3"
        | "train_spd_branches"
        | "train_spd&level" => {}
        // 暖机减时／武道即时完成不是速度；未知族不猜百分比。
        _ => return None,
    }

    let (base, condition) = description.split_once("如果").unwrap_or((description, ""));
    let mut value = if matches!(group, "train_spd_branches" | "train_spd&level") {
        0.0
    } else {
        training_percent(base, "专精技能训练速度")?
    };
    if let Some(clause) = condition.strip_prefix("本次训练专精技能至") {
        let (required, rest) = vup_value(clause)?;
        let effect = rest.strip_prefix("级，")?;
        if target.specialization_level == Some(required.parse().ok()?) {
            let effect = effect.strip_prefix("则").unwrap_or(effect);
            let anchor = if group == "train_spd&level" {
                "专精技能训练速度"
            } else {
                "训练速度额外"
            };
            value += training_percent(effect, anchor)?;
        }
    } else if let Some(clause) = condition.strip_prefix("训练位干员分支为") {
        let (branches, effect) = clause.split_once("，则")?;
        if target
            .branch
            .as_deref()
            .is_some_and(|branch| keyword_texts(branches).any(|name| name == branch))
        {
            value += training_percent(effect, "训练速度额外")?;
        }
    } else if !condition.is_empty() {
        return None;
    }
    Some(value)
}

/// 从描述里的富文本标签提取术语 id（`<$cc.tag.sees>` → `cc.tag.sees`）。
fn description_term_id(description: &str) -> Option<String> {
    let start = description.find("<$cc.")? + "<$cc.".len();
    let rest = &description[start..];
    let end = rest.find('>')?;
    let term = &rest[..end];
    (term.starts_with("g.") || term.starts_with("tag.") || term.starts_with("nation."))
        .then(|| format!("cc.{term}"))
}

/// 旧 WAL 的技能条件取描述中第一个 cc 标签，不校验后续句式。
fn description_cc_tag(description: &str) -> Option<&str> {
    let start = description.find("<$cc.")? + 2;
    description[start..].split_once('>').map(|(term, _)| term)
}

/// 制造站「当前制造站内每个<$cc.*><@cc.kw>名称</></>…」的术语与效果。
fn manufacture_term_effect(description: &str) -> Option<(&str, &str)> {
    let rest = description.strip_prefix("进驻制造站时，当前制造站内每个<$")?;
    let (term, rest) = rest.split_once("><@cc.kw>")?;
    let (label, effect) = rest.split_once("</></>")?;
    (!label.is_empty() && !label.contains('<')).then_some((term, effect))
}

/// 当前制造站内某组技能类别术语命中的不同技能组数。
fn room_skill_class_count(context: &RoomMemberContext<'_>, term: &str) -> Option<i64> {
    let terms = [term, "cc.sk.manu2", "cc.sk.manu3"];
    let terms = if term == "cc.sk.manu1" && has_standard_conversion(context) {
        &terms[..]
    } else {
        &terms[..1]
    };
    let mut names = HashSet::new();
    for term in terms {
        let members = term_member_names(context.package, term);
        if context.elapsed && (!term.starts_with("cc.sk.") || members.is_empty()) {
            return None;
        }
        names.extend(members);
    }
    if names.is_empty() {
        return Some(0);
    }
    let mut count = 0_i64;
    for inst in context.room_members {
        let mut groups = HashSet::new();
        let buffs = match context.active.get(inst) {
            Some(buffs) => buffs,
            None if context.elapsed => return None,
            None => continue,
        };
        for buff in buffs {
            let name = context
                .package
                .record(crate::trading::BUILDING_TABLE, "Buffs", &buff.buff_id)
                .and_then(|record| record.str("BuffName"));
            let name = match name {
                Some(name) => name,
                None if context.elapsed => return None,
                None => continue,
            };
            if names.contains(name) {
                groups.insert(buff_group_key(&buff.buff_id));
            }
        }
        count += groups.len() as i64;
    }
    Some(count)
}

/// 当前房间是否存在“莱茵/红松技能视作标准化”的转换技能。
fn has_standard_conversion(context: &RoomMemberContext<'_>) -> bool {
    context.room_members.iter().any(|inst| {
        context.active.get(inst).is_some_and(|buffs| {
            buffs
                .iter()
                .any(|buff| buff.buff_id.starts_with("manu_skill_change"))
        })
    })
}

/// 指定干员集合里命中术语名单的人数。
fn term_count<'a>(
    chars: impl IntoIterator<Item = &'a String>,
    package: &Package,
    term_id: &str,
) -> i64 {
    let names = term_member_names(package, term_id);
    if names.is_empty() {
        return 0;
    }
    chars
        .into_iter()
        .filter(|char_id| {
            character_name(package, char_id)
                .is_some_and(|name| names.iter().any(|candidate| candidate == name))
        })
        .count() as i64
}

/// 按内容包名称匹配已知名单；缺失记录与查到零名干员不是一回事。
fn named_member_count(
    chars: &[String],
    package: &Package,
    names: &[impl AsRef<str>],
) -> Option<i64> {
    chars.iter().try_fold(0_i64, |count, char_id| {
        let name = character_name(package, char_id)?;
        Some(count + i64::from(names.iter().any(|candidate| candidate.as_ref() == name)))
    })
}

fn manufacture_member_speed_value(
    description: &str,
    context: &RoomMemberContext<'_>,
) -> Option<f64> {
    let (term, effect) = manufacture_term_effect(description)?;
    let (value, "的生产力") = vup_value(effect.strip_prefix("干员为自身")?)? else {
        return None;
    };
    let names = term_member_names(context.package, term);
    if description_term_id(description).as_deref() != Some(term) || names.is_empty() {
        return None;
    }
    let count = named_member_count(context.room_chars, context.package, &names)?;
    Some(positive_percent(value)? * count as f64)
}

fn manufacture_skill_speed_value(
    description: &str,
    context: &RoomMemberContext<'_>,
) -> Option<f64> {
    let (term, effect) = manufacture_term_effect(description)?;
    let effect = effect.strip_prefix("技能").unwrap_or(effect);
    let (value, "的生产力") = vup_value(effect.strip_prefix("为自身")?)? else {
        return None;
    };
    let count = room_skill_class_count(context, term)?;
    Some(positive_percent(value)? * count as f64)
}

fn manufacture_skill_capacity_value(
    description: &str,
    context: &RoomMemberContext<'_>,
) -> Option<i64> {
    let (term, per_skill) = manufacture_capacity_term(description)?;
    Some(per_skill.saturating_mul(room_skill_class_count(context, term)?))
}

fn manufacture_capacity_term(description: &str) -> Option<(&str, i64)> {
    let (term, effect) = manufacture_term_effect(description)?;
    let (value, "的仓库上限容量") = vup_value(effect.strip_prefix("技能为自身")?)?
    else {
        return None;
    };
    let per_skill = value.strip_prefix('+')?.parse::<i64>().ok()?;
    if per_skill <= 0 {
        return None;
    }
    Some((term, per_skill))
}

/// 同房具名条件：普通名称或带 TermDescriptionDict 的别名名单。
fn same_room_named_speed_value(description: &str, context: &RoomMemberContext<'_>) -> Option<f64> {
    let (base, target, effect) = if let Some(rest) = description.strip_prefix("进驻制造站时，当与")
    {
        let (target, effect) = rest.split_once("在同一个制造站时，")?;
        let effect = effect
            .strip_prefix("<@cc.kw>作战记录</>类配方的生产力")
            .or_else(|| effect.strip_prefix("<@cc.kw>贵金属</>类配方的生产力"))?;
        (0.0, target, effect)
    } else {
        let rest = description.strip_prefix("进驻贸易站时，订单获取效率")?;
        let (base, rest) = vup_value(rest)?;
        let base = positive_percent(base)?;
        if rest.is_empty() {
            return Some(base);
        }
        let (target, effect) = rest
            .strip_prefix("；当与")?
            .split_once("在同一个贸易站时，")?;
        (base, target, effect.strip_prefix("订单获取效率额外")?)
    };
    let (value, "") = vup_value(effect)? else {
        return None;
    };
    let extra = positive_percent(value)?;
    let name = target.strip_prefix("<@cc.kw>")?.strip_suffix("</>")?;
    let count = if let Some(term) = name.strip_prefix("<$cc.") {
        let (term, label) = term.split_once('>')?;
        let label = label.strip_suffix("</>")?;
        let names = term_member_names(context.package, &format!("cc.{term}"));
        if !names.iter().any(|name| name == label) {
            return None;
        }
        named_member_count(context.room_chars, context.package, &names)?
    } else if !name.is_empty() && !name.contains('<') {
        named_member_count(context.room_chars, context.package, &[name])?
    } else {
        return None;
    };
    Some(base + if count > 0 { extra } else { 0.0 })
}

/// 有至少一名命中术语的干员进驻的设施槽位数（同房多人只计一间）。
fn rooms_with_term(
    context: &RoomMemberContext<'_>,
    term_id: &str,
    exclude_activity_room: bool,
) -> i64 {
    context
        .slots
        .iter()
        .filter(|(_, room, _, _)| !exclude_activity_room || room != "PRIVATE")
        .filter(|(_, _, _, members)| {
            let chars = members
                .iter()
                .filter_map(|inst| context.stationed.get(inst));
            term_count(chars, context.package, term_id) > 0
        })
        .count() as i64
}

/// 「工作场所」口径：输出型设施，不含宿舍/私人房间。
fn is_work_place(room_type: &str) -> bool {
    matches!(
        room_type,
        "CONTROL"
            | "POWER"
            | "MANUFACTURE"
            | "TRADING"
            | "MEETING"
            | "HIRE"
            | "TRAINING"
            | "WORKSHOP"
    )
}

/// 指定显示名是否进驻任一工作场所（副手不在 `roomSlots`，天然排除）。
fn name_in_work_place(context: &RoomMemberContext<'_>, name: &str) -> bool {
    context.slots.iter().any(|(_, room_type, _, members)| {
        is_work_place(room_type)
            && members.iter().any(|inst| {
                context
                    .stationed
                    .get(inst)
                    .and_then(|char_id| character_name(context.package, char_id))
                    == Some(name)
            })
    })
}

/// 具名组合技能检查进驻；训练室条件只接受协助位。
fn stationed_name(context: &RoomMemberContext<'_>, name: &str, room: Option<&str>) -> bool {
    context.slots.iter().any(|(_, kind, _, members)| {
        if room.map_or(kind == "PRIVATE", |room| kind != room) {
            return false;
        }
        members.iter().any(|inst| {
            (room != Some("TRAINING") || context.training_helpers.contains(inst))
                && context
                    .stationed
                    .get(inst)
                    .and_then(|char_id| character_name(context.package, char_id))
                    == Some(name)
        })
    })
}

#[derive(Default)]
struct PowerLinks<'a> {
    extra_facilities: i64,
    manufacture_speed: std::collections::BTreeMap<&'a str, f64>,
}

fn power_links<'a>(
    slots: &[(String, String, i64, Vec<i64>)],
    active: &'a HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
    package: &Package,
) -> PowerLinks<'a> {
    let stations: Vec<_> = slots
        .iter()
        .filter(|(_, room, _, _)| room == "POWER")
        .collect();
    let mut links = PowerLinks::default();
    for (slot, _, _, members) in &stations {
        for buff in members.iter().filter_map(|inst| active.get(inst)).flatten() {
            let desc = &buff.description;
            match buff_group_key(&buff.buff_id) {
                "power_count" => {
                    let Some(term) = description_term_id(desc) else {
                        continue;
                    };
                    let others = stations
                        .iter()
                        .filter(|(other, _, _, _)| other != slot)
                        .flat_map(|(_, _, _, members)| members)
                        .filter_map(|inst| char_ids.get(inst));
                    if term_count(others, package, &term) == 0 {
                        links.extra_facilities = links
                            .extra_facilities
                            .max(number_after(desc, "额外").unwrap_or(0));
                    }
                }
                "power_prod_spd_P" => {
                    if let (Some(name), Some(speed)) = (
                        keyword_after(desc, "进驻发电站时"),
                        parse_percent_values(desc).first().copied(),
                    ) {
                        let bonus = links.manufacture_speed.entry(name).or_default();
                        *bonus = bonus.max(speed);
                    }
                }
                _ => {}
            }
        }
    }
    links
}

fn partner_speed_value(
    family: &str,
    desc: &str,
    inst: i64,
    context: &RoomMemberContext<'_>,
) -> Option<f64> {
    let (base, matched, extra) = match family {
        "power_rec_spd_ext&faction" | "power_rec_spd_ext&tag" => {
            let term = description_term_id(desc)?;
            let others = context
                .slots
                .iter()
                .filter(|(_, room, _, _)| room == "POWER")
                .flat_map(|(_, _, _, members)| members)
                .filter(|other| **other != inst)
                .filter_map(|other| context.stationed.get(other));
            (
                0.0,
                term_count(others, context.package, &term) > 0,
                percent_after(desc, desc.find("则")?)?,
            )
        }
        "power_rec_spd_P" | "power_rec_spd_P2" | "hire_spd_cost&char" => {
            let Some((base, condition)) = desc.split_once("如果") else {
                return parse_percent_values(desc).first().copied();
            };
            let name = keyword_after(condition, "")?;
            let room = [
                ("控制中枢", "CONTROL"),
                ("制造站", "MANUFACTURE"),
                ("训练室协助位", "TRAINING"),
            ]
            .into_iter()
            .find(|(label, _)| condition.contains(label))?
            .1;
            (
                parse_percent_values(base).first().copied().unwrap_or(0.0),
                stationed_name(context, name, Some(room)),
                percent_after(condition, condition.find("则")?)?,
            )
        }
        "trade_ord_spd&par" if context.trade_partner_presence => {
            let (base, condition) = desc.split_once("；当前贸易站内存在")?;
            let term = description_term_id(condition)?;
            (
                parse_percent_values(base).first().copied()?,
                term_count(context.room_chars, context.package, &term) > 0,
                percent_after(condition, condition.find("订单获取效率额外")?)?,
            )
        }
        "trade_ord_spd_ext" => {
            let (base, condition) = desc.split_once("；当")?;
            let name = keyword_after(condition, "")?;
            (
                parse_percent_values(base).first().copied()?,
                stationed_name(context, name, None),
                percent_after(condition, condition.find("订单获取效率额外")?)?,
            )
        }
        "trade_ord_spd&cost_P" => (
            0.0,
            named_member_count(
                context.room_chars,
                context.package,
                &[keyword_after(desc, "当与")?],
            )? > 0,
            *parse_percent_values(desc).first()?,
        ),
        _ => return None,
    };
    Some(base + if matched { extra } else { 0.0 })
}

/// 房间内/全基建条件型速度技能。返回 `None` 表示不是本函数识别的条件句式。
fn conditional_speed_value(
    description: &str,
    context: Option<&RoomMemberContext<'_>>,
) -> Option<f64> {
    let percentages = parse_percent_values(description);
    let first = percentages.first().copied().unwrap_or(0.0);
    if description.contains("<$cc.sk.") && description.contains("为自身") {
        let context = context?;
        // 旧 WAL 继续按第一条术语和首个百分比求值。
        let count = room_skill_class_count(context, description_cc_tag(description)?)?;
        return Some(first * count as f64);
    }
    // 莱茵生命：除自身外每名在岗莱茵干员 +3%，最多 5 名。
    if description.contains("无人机充能速度")
        && description.contains("除自身以外")
        && description.contains("干员")
    {
        let context = context?;
        let term = description_term_id(description)?;
        let count = stationed_term_count_scoped(
            context.slots,
            context.stationed,
            context.package,
            &term,
            context.activity_room_exclusion && description.contains("活动室"),
        )
            .saturating_sub(1)
            .min(number_after(description, "最多").unwrap_or(5).max(0));
        return Some(first + percentages.get(1).copied().unwrap_or(0.0) * count as f64);
    }
    // 无人机上限：每完整 10 架 +1% 充能，封顶 25%。
    if description.contains("无人机上限") && description.contains("无人机充能速度") {
        let context = context?;
        let step = number_after(description, "每").unwrap_or(10).max(1);
        let per = percent_after(description, description.find("每")?)?;
        let cap = description
            .find("最多")
            .and_then(|pos| percent_after(description, pos))
            .unwrap_or(0.25);
        let steps = (context.labor_capacity.max(0) / step) as f64;
        return Some((steps * per).min(cap));
    }
    // 狐火：其他干员的订单效率归零，每名其他干员为自身提供固定订单效率。
    if description.contains("订单获取效率")
        && description.contains("全部归零")
        && description.contains("每人为自身")
    {
        let context = context?;
        return Some(first * context.room_chars.len().saturating_sub(1) as f64);
    }
    // 赫德雷：指定干员进驻任一工作场所时，每个命中名字追加一份效率。
    if description.contains("入驻") && description.contains("工作场所") {
        let context = context?;
        let mut matched = HashSet::new();
        for name in keyword_texts(description) {
            if name != "工作场所" && name_in_work_place(context, name) {
                matched.insert(name);
            }
        }
        let extra = percentages.get(1).copied().unwrap_or(0.0);
        return Some(first + extra * matched.len() as f64);
    }
    if description.contains("贸易站内除自身以外每名处于工作状态的干员") {
        let context = context?;
        let others = context.working_room_chars.len().saturating_sub(1) as f64;
        return Some(first * others);
    }
    if description.contains("每有一个") && description.contains("干员进驻贸易站") {
        let context = context?;
        let term = description_term_id(description)?;
        let count = term_count(context.working_room_chars, context.package, &term);
        return Some(first * count as f64);
    }
    if description.contains("同个贸易站中每有") {
        let context = context?;
        let term = description_term_id(description)?;
        let count = term_count(context.working_room_chars, context.package, &term);
        let mut value = first * count as f64;
        if description.contains("当与") {
            if let Some(name) = keyword_after(description, "当与") {
                if room_has_name(context.package, context.room_chars, name) {
                    value += percentages.get(1).copied().unwrap_or(0.0);
                }
            }
        }
        return Some(value);
    }
    if description.contains("会客室每级") {
        let context = context?;
        let per_level = percentages.get(1).copied().unwrap_or(0.0);
        let cap = percentages.get(2).copied().unwrap_or(f64::INFINITY);
        return Some(first + (per_level * context.meeting_level_sum as f64).min(cap));
    }
    if description.contains("制造站每有") && description.contains("配方") {
        let context = context?;
        return Some(
            first + percentages.get(1).copied().unwrap_or(0.0) * context.formula_type_count as f64,
        );
    }
    // 基建内每有一间进驻某派系的设施：基础 + 房间数 × 额外，支持房间数上限。
    if description.contains("每有一间") && description.contains("设施") {
        let context = context?;
        let term = description_term_id(description)?;
        let rooms = rooms_with_term(
            context,
            &term,
            context.activity_room_exclusion && description.contains("活动室"),
        );
        let cap = number_after(description, "最多").unwrap_or(rooms).max(0);
        let rooms = rooms.min(cap) as f64;
        let base = parse_percent_values(&description[..description.find("每有一间")?])
            .last()
            .copied()
            .unwrap_or(0.0);
        let per = if base > 0.0 {
            percentages.get(1).copied().unwrap_or(0.0)
        } else {
            first
        };
        return Some(base + per * rooms);
    }
    if description.contains("当与")
        && (description.contains("同一个制造站") || description.contains("同一个贸易站"))
    {
        let context = context?;
        let matched = if let Some(term) = description_term_id(description) {
            term_count(context.working_room_chars, context.package, &term) > 0
        } else if let Some(name) = keyword_after(description, "当与") {
            room_has_name(context.package, context.room_chars, name)
        } else {
            false
        };
        return Some(
            first
                + if matched {
                    percentages.get(1).copied().unwrap_or(0.0)
                } else {
                    0.0
                },
        );
    }
    // 全基建派系计数：「基建内每有 N 名<派系>干员」，可带「最多 N 名」。
    let personnel_count = description.find("每有").is_some_and(|every| {
        let tail = &description[every..];
        tail.find("干员")
            .is_some_and(|role| tail[..role].contains("名"))
    });
    if description.contains("基建内") && personnel_count {
        let context = context?;
        let term = description_term_id(description)?;
        let count = stationed_term_count_scoped(
            context.slots,
            context.stationed,
            context.package,
            &term,
            context.activity_room_exclusion && description.contains("活动室"),
        );
        let cap = number_after(description, "最多").unwrap_or(count).max(0);
        let count = count.min(cap) as f64;
        return Some(first + percentages.get(1).copied().unwrap_or(0.0) * count);
    }
    None
}

/// 杜林族术语（`trade_ord_line_durin` 的计数口径）。
const DURIN_TERM: &str = "cc.tag.durin";

/// 本贸易站干员的产线提供技能额外提供的赤金生产线数。
fn durin_provider_lines(buffs: &[ActiveBuff], durin_count: i64) -> i64 {
    if durin_count <= 0 {
        return 0;
    }
    let mut lines = 0;
    for buff in buffs
        .iter()
        .filter(|buff| buff.buff_id.starts_with("trade_ord_line_durin"))
    {
        let cap = number_after(&buff.description, "最多").unwrap_or(4).max(0);
        let per = number_after(&buff.description, "提供").unwrap_or(1).max(0);
        lines += durin_count.min(cap) * per;
    }
    lines
}

/// 赤金生产线上下文：制造站基础线、各贸易站杜林提供线，以及跨站共享的绮良/鸿雪提供线。
#[derive(Debug, Clone, Copy, Default)]
struct GoldLineProviders {
    durin: i64,
    global: i64,
}

struct GoldContext {
    base: i64,
    global: bool,
    global_durin_lines: i64,
    global_provider_lines: i64,
    providers: HashMap<String, GoldLineProviders>,
}

impl GoldContext {
    fn lines_for_slot(&self, slot: &str) -> i64 {
        let own = self.providers.get(slot).copied().unwrap_or_default();
        if !self.global {
            return self.base.saturating_add(own.durin);
        }
        self.base
            .saturating_add(self.global_durin_lines)
            .saturating_add(self.global_provider_lines.saturating_sub(own.global))
    }
}

fn gold_context(
    state: &mut PlayerState,
    package: &Package,
    slots: &[(String, String, i64, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
) -> GoldContext {
    // 没有产线提供技能时不必解析术语名单（省掉逐干员读角色表）。
    let has_provider = slots.iter().any(|(_, room_type, _, members)| {
        room_type == "TRADING"
            && members.iter().any(|inst| {
                active.get(inst).is_some_and(|buffs| {
                    buffs
                        .iter()
                        .any(|buff| buff.buff_id.starts_with("trade_ord_line_durin"))
                })
            })
    });
    let base = gold_line_base(state, package, slots);
    let activity_room_exclusion =
        crate::building_skills::activity_room_exclusion_enabled(state);
    let durin_excludes_activity = slots
        .iter()
        .filter(|(_, room, _, _)| room == "TRADING")
        .flat_map(|(_, _, _, members)| members)
        .filter_map(|inst| active.get(inst))
        .flatten()
        .any(|buff| {
            buff.buff_id.starts_with("trade_ord_line_durin")
                && buff.description.contains("活动室")
        });
    let durin_count = if has_provider {
        stationed_term_count_scoped(
            slots,
            char_ids,
            package,
            DURIN_TERM,
            activity_room_exclusion && durin_excludes_activity,
        )
    } else {
        0
    };
    let global = trade_gold_line_global_enabled(state);
    let mut providers = HashMap::<String, GoldLineProviders>::new();
    for (slot, _, _, members) in slots.iter().filter(|(_, room, _, _)| room == "TRADING") {
        let mut lines = GoldLineProviders::default();
        for buffs in members.iter().filter_map(|inst| active.get(inst)) {
            lines.durin = lines
                .durin
                .saturating_add(durin_provider_lines(buffs, durin_count));
        }
        providers.insert(slot.clone(), lines);
    }
    if global {
        let global_base = base.saturating_add(
            providers
                .values()
                .map(|provider| provider.durin)
                .fold(0_i64, i64::saturating_add),
        );
        for (slot, _, _, members) in slots.iter().filter(|(_, room, _, _)| room == "TRADING") {
            let mut added = 0_i64;
            for buff in members
                .iter()
                .filter_map(|inst| active.get(inst))
                .flatten()
                .filter(|buff| buff.buff_id.starts_with("trade_ord_line_gold"))
            {
                added = added
                    .saturating_add(gold_line_provider_value(&buff.description, global_base));
            }
            if let Some(lines) = providers.get_mut(slot) {
                lines.global = added;
            }
        }
    }
    let global_durin_lines = providers
        .values()
        .map(|provider| provider.durin)
        .fold(0_i64, i64::saturating_add);
    let global_provider_lines = providers
        .values()
        .map(|provider| provider.global)
        .fold(0_i64, i64::saturating_add);
    GoldContext {
        base,
        global,
        global_durin_lines,
        global_provider_lines,
        providers,
    }
}
/// 设施数量类技能族（`manu_prod_spd&power` / `&manu` / `&trade`）：官方把这些单独算进 `buff.sSpeed`，
/// 且「其他干员提供的生产力全部归零」不影响这部分（技能描述括号里明确排除了「根据设施数量提供加成的生产力」）。
fn facility_family(buff_id: &str) -> bool {
    buff_id.starts_with("manu_prod_spd&power")
        || buff_id.starts_with("manu_prod_spd&manu")
        || buff_id.starts_with("manu_prod_spd&trade")
}

/// 「仓库容量上限 +N」：从关键词之后的第一个带符号整数读取（可位于 vup/vdown 标签内）。
fn capacity_points(description: &str) -> Option<i64> {
    let (_, rest) = description.split_once("仓库容量上限")?;
    first_signed_number(rest)
}

/// 每格仓库容量 → 生产力（`manu_prod_spd_variable` / `_variable3`）。
fn warehouse_capacity_speed_value(buff_id: &str, description: &str, capacity: i64) -> Option<f64> {
    let capacity = capacity.max(0) as f64;
    if capacity <= 0.0 {
        return Some(0.0);
    }
    if buff_id.starts_with("manu_prod_spd_variable3") {
        let low = percent_after(description, description.find("格以下")?)?;
        let high = percent_after(description, description.find("大于")?)?;
        let below = capacity.min(16.0);
        let above = (capacity - 16.0).max(0.0);
        return Some(below * low + above * high);
    }
    let anchor = description.find("每格仓库容量")?;
    Some(capacity * percent_after(description, anchor)?)
}

fn scale_capacity(description: &str, value: i64, members: i64, bottles: i64) -> i64 {
    if description.contains("乌萨斯特饮") {
        let step = number_after(description, "每有").unwrap_or(1).max(1);
        value.saturating_mul(bottles.max(0) / step)
    } else if description.contains("每个当前制造站内干员") {
        value.saturating_mul(members.max(0))
    } else {
        value
    }
}

/// 单名干员提供的仓库容量加成（格），同组多档取绝对增量最大者。
fn member_capacity_bonus(
    inst: i64,
    buffs: &[ActiveBuff],
    members: i64,
    pool: &HashMap<String, i64>,
    context: Option<&RoomMemberContext<'_>>,
) -> Option<i64> {
    let mut best: HashMap<String, i64> = HashMap::new();
    for buff in buffs {
        let desc = buff.description.as_str();
        let drop_capacity = context
            .filter(|context| context.elapsed)
            .filter(|_| buff_group_key(&buff.buff_id) == "manu_prod_spd_addition&cost");
        if !desc.contains("仓库容量上限")
            && !buff.buff_id.starts_with("manu_skill_limit")
            && drop_capacity.is_none()
        {
            continue;
        }
        let elapsed_skill_limit = context
            .filter(|context| context.elapsed && buff.buff_id.starts_with("manu_skill_limit"));
        // 旧 WAL 仍跳过此句式，不把固定值误当完整容量。
        if desc.contains("技能为自身") && elapsed_skill_limit.is_none() {
            continue;
        }
        if !buff_targets_match(
            &buff.targets,
            context.and_then(|context| context.formula_type),
        ) {
            continue;
        }
        let value = if let Some(context) = drop_capacity {
            if mood_drop(context, inst) > number_after(desc, "大于")? as f64 {
                number_after(desc, "仓库容量")?
            } else {
                0
            }
        } else if let Some(context) = elapsed_skill_limit {
            manufacture_skill_capacity_value(desc, context)?
        } else if buff.buff_id.starts_with("manu_skill_limit") {
            let Some(context) = context else {
                continue;
            };
            let count = room_skill_class_count(context, "cc.sk.manu2")?;
            number_after(desc, "自身")
                .unwrap_or(0)
                .saturating_mul(count)
        } else {
            let Some(value) = capacity_points(desc) else {
                continue;
            };
            value
        };
        let bottles = pool.get("bd_tachanka").copied().unwrap_or(0);
        let value = scale_capacity(desc, value, members, bottles);
        let group = buff_group_key(&buff.buff_id).to_string();
        match best.get(&group).copied() {
            Some(previous) if value.abs() <= previous.abs() => {}
            _ => {
                best.insert(group, value);
            }
        }
    }
    Some(best.values().copied().sum())
}

/// 当前制造站所有在岗干员提供的仓库容量加成合计。
fn manufacture_capacity_bonus(
    members: &[i64],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    pool: &HashMap<String, i64>,
    context: Option<&RoomMemberContext<'_>>,
) -> Option<i64> {
    let mut total = 0_i64;
    for inst in members {
        let buffs = active.get(inst)?;
        total = total.saturating_add(member_capacity_bonus(
            *inst,
            buffs,
            members.len() as i64,
            pool,
            context,
        )?);
    }
    Some(total)
}

fn largest_sum(mut values: Vec<i64>, seats: usize) -> Option<i64> {
    values.sort_unstable_by(|a, b| b.cmp(a));
    values.into_iter().take(seats).try_fold(0_i64, i64::checked_add)
}

/// 允许所有命中派系的干员同时进驻中枢。当前包其余特饮词条只消费或判断数量。
fn bottle_bound(package: &Package, roster: &[String], buff: &ActiveBuff) -> Option<i64> {
    let desc = &buff.description;
    // 只支持单处引用的固定产出和中枢派系计数。遇到其他可变来源，不能用空上下文估计。
    if desc.matches("bd_tachanka").count() != 1
        || [
            "转化为", "宿舍和活动室以外", "每个招募位", "宿舍内每有", "当前宿舍每级提供",
            "当自身心情大于", "当自身心情处于",
        ].iter().any(|phrase| desc.contains(*phrase))
    {
        return None;
    }
    let mut ctx = crate::resource_points::ResourcePointCtx::default();
    if desc.contains("名<$cc.") || desc.contains("中枢内每有") {
        let (_, tail) = desc.split_once("中枢内每有")?;
        if desc.contains(['；', ';']) || desc.contains("，同时") {
            return None;
        }
        let term = description_term_id(tail)?;
        ctx.control_factions.insert(term.clone(), term_count(roster, package, &term));
    }
    let points = crate::resource_points::resource_point_produce(std::slice::from_ref(buff), &ctx, None);
    Some(points.get("bd_tachanka").copied().unwrap_or(0).max(0))
}

/// 每名干员按命中的不同技能组计数，允许标准化转换始终生效。
fn skill_count_bound(
    package: &Package,
    workers: &[Vec<ActiveBuff>],
    term: &str,
    seats: usize,
) -> Option<i64> {
    largest_sum(skill_counts(package, workers, term, true)?, seats)
}

fn skill_counts(
    package: &Package,
    workers: &[Vec<ActiveBuff>],
    term: &str,
    convert: bool,
) -> Option<Vec<i64>> {
    let mut names: HashSet<_> = term_member_names(package, term).into_iter().collect();
    if convert && term == "cc.sk.manu1" {
        names.extend(term_member_names(package, "cc.sk.manu2"));
        names.extend(term_member_names(package, "cc.sk.manu3"));
    }
    let mut counts = Vec::new();
    for buffs in workers {
        let mut groups = HashSet::new();
        for buff in buffs {
            let name = package.record(crate::trading::BUILDING_TABLE, "Buffs", &buff.buff_id)?
                .str("BuffName")?;
            if names.contains(name) {
                groups.insert(buff_group_key(&buff.buff_id));
            }
        }
        counts.push(i64::try_from(groups.len()).ok()?);
    }
    Some(counts)
}

/// 当前时间轴、固定房型与干员养成下，任意制造配方新投影的 buff.capacity 上界。
/// 每人仅能驻扎一处。忽略配方限制、负贡献和涣散，独立放宽每项技能的触发条件。
/// 旧投影可能在求值失败时保留，调用方须另取其与本上界的最大值。
pub fn manufacture_capacity_bonus_bound(
    package: &Package,
    state: &mut PlayerState,
    seats: usize,
) -> Option<i64> {
    crate::accrue::building_clock(state)?;
    let members = i64::try_from(seats).ok()?;
    let rooms: HashSet<_> = room_slots_of(state).into_iter().map(|(_, room, _, _)| room).collect();
    let mut roster = Vec::new();
    let mut workers = Vec::new();
    let mut sources = Vec::new();
    for key in state.object_keys(&["troop", "chars"])? {
        let Some(id) = state.get_str(&["troop", "chars", &key, "charId"]) else {
            continue;
        };
        let level = state.get_i64(&["troop", "chars", &key, "level"]).unwrap_or(1);
        let phase = state.get_i64(&["troop", "chars", &key, "evolvePhase"]).unwrap_or(0);
        for room in &rooms {
            let buffs = active_buffs_with_slot_selection(package, &id, level, phase, room, false, true);
            sources.extend(buffs.iter().filter(|b| b.description.contains("bd_tachanka")).cloned());
            if room == "MANUFACTURE" && !buffs.is_empty() {
                workers.push(buffs);
            }
        }
        roster.push(id);
    }
    let bottles = sources.iter().try_fold(0_i64, |sum, buff| {
        sum.checked_add(bottle_bound(package, &roster, buff)?)
    })?;
    let mut bounds = Vec::new();
    for buffs in &workers {
        let mut best = HashMap::<&str, i64>::new();
        for buff in buffs {
            let desc = &buff.description;
            let group = buff_group_key(&buff.buff_id);
            let value = if group == "manu_prod_spd_addition&cost" {
                number_after(desc, "仓库容量")?
            } else if buff.buff_id.starts_with("manu_skill_limit") {
                let (term, per_skill) = manufacture_capacity_term(desc)?;
                per_skill.checked_mul(skill_count_bound(package, &workers, term, seats)?)?
            } else if let Some(fixed) = capacity_points(desc) {
                fixed
            } else {
                continue;
            };
            let bound = scale_capacity(desc, value, members, bottles);
            let entry = best.entry(group).or_default();
            *entry = (*entry).max(bound);
        }
        bounds.push(best.into_values().try_fold(0_i64, i64::checked_add)?);
    }
    largest_sum(bounds, seats)
}

/// variable2 家族：分母来自房间成员固定效率，由房间级单独汇总，避免逐干员重复计。
fn station_scaled_family(buff_id: &str) -> bool {
    buff_id.starts_with("manu_prod_spd_variable2") || buff_id.starts_with("trade_ord_spd_variable2")
}

/// 订单上限驱动的贸易效率（`trade_ord_spd_variable` / `_variable3`）；variable2 不走此分支。
fn trade_limit_speed_family(buff_id: &str) -> bool {
    buff_id.starts_with("trade_ord_spd_variable") && !buff_id.starts_with("trade_ord_spd_variable2")
}

/// 配方 targets 与当前制造配方匹配；空 targets 表示不限。
pub(crate) fn buff_targets_match(targets: &[String], formula_type: Option<&str>) -> bool {
    if targets.is_empty() {
        return true;
    }
    let Some(formula_type) = formula_type else {
        return false;
    };
    fn suffix(value: &str) -> &str {
        value.split_once('_').map(|(_, tail)| tail).unwrap_or(value)
    }
    targets
        .iter()
        .any(|target| target == formula_type || suffix(target) == suffix(formula_type))
}

/// 市井之道 / 摊贩经济：实时订单数或订单差 → 订单获取效率。
fn order_state_speed_value(
    buff_id: &str,
    description: &str,
    stock: i64,
    stock_limit: i64,
) -> Option<f64> {
    if buff_id.starts_with("trade_ord_limit_count") {
        let anchor = description.find("每有")?;
        return Some(percent_after(description, anchor)? * stock.max(0) as f64);
    }
    if buff_id.starts_with("trade_ord_limit_diff") {
        let anchor = description.find("每差")?;
        return Some(percent_after(description, anchor)? * (stock_limit - stock).abs() as f64);
    }
    None
}

/// 市井之道：其他干员每完整 10% 固定订单效率，降低 1 格订单上限。
fn member_order_limit_delta(buffs: &[ActiveBuff], other_fixed: f64) -> i64 {
    let other_fixed = other_fixed.max(0.0);
    let mut best: HashMap<String, i64> = HashMap::new();
    for buff in buffs
        .iter()
        .filter(|buff| buff.buff_id.starts_with("trade_ord_limit_count"))
    {
        let Some(step) = parse_percent_values(&buff.description).first().copied() else {
            continue;
        };
        if step <= 0.0 {
            continue;
        }
        let penalty = (other_fixed / step + 1e-9).floor().max(0.0) as i64;
        let group = buff_group_key(&buff.buff_id).to_string();
        let best_value = best.entry(group).or_insert(0);
        if penalty > *best_value {
            *best_value = penalty;
        }
    }
    -best.values().copied().sum::<i64>()
}

/// 房间内所有市井之道持有者按「其他干员固定效率」分别计算降上限，再跨人求和。
fn trade_order_limit_delta(
    members: &[i64],
    member_fixed: &[f64],
    active: &HashMap<i64, Vec<ActiveBuff>>,
) -> Option<i64> {
    let fixed_total: f64 = member_fixed.iter().sum();
    let mut total = 0_i64;
    for (index, inst) in members.iter().enumerate() {
        let buffs = active.get(inst)?;
        total = total.saturating_add(member_order_limit_delta(
            buffs,
            fixed_total - member_fixed.get(index).copied().unwrap_or(0.0),
        ));
    }
    Some(total)
}

/// 「每个订单上限 +N%」与「每 N 个订单上限 +M%，封顶 C%」。
///
/// 输入是 `buff.limit`（干员提供的订单上限增量），不是站级 `stockLimit`；负增量按 0 处理。
fn trade_limit_speed_value(buff_id: &str, description: &str, limit: i64) -> Option<f64> {
    let limit = limit.max(0) as f64;
    if limit <= 0.0 {
        return Some(0.0);
    }
    let limit_anchor = description.find("订单上限")?;
    if buff_id.starts_with("trade_ord_spd_variable3") {
        let step = number_after(description, "每")?.max(1) as f64;
        let per = percent_after(description, limit_anchor)?;
        let cap = description
            .find("最多提供")
            .and_then(|pos| percent_after(description, pos))
            .unwrap_or(1.0);
        return Some(((limit / step).floor() * per).min(cap));
    }
    let per = percent_after(description, limit_anchor)?;
    Some(limit * per)
}

/// 暖机曲线：首小时基础值，此后每小时递增，最终封顶。
pub fn ramp_speed_value(description: &str, warmup_sec: i64) -> Option<f64> {
    if description.contains("单次工作时长达到") {
        let threshold = number_after(description, "达到")?.max(0) * 3600;
        if warmup_sec < threshold {
            return Some(0.0);
        }
        let anchor = description.find("生产力")?;
        return percent_after(description, anchor);
    }
    if !description.contains("最终达到") || !description.contains("每小时") {
        return None;
    }
    let percentages = parse_percent_values(description);
    let (first, per_hour, final_value) = if description.contains("此后每小时") {
        (
            percentages.first().copied()?,
            percentages.get(1).copied()?,
            percentages.get(2).copied()?,
        )
    } else {
        (
            0.0,
            percentages.first().copied()?,
            percentages.get(1).copied()?,
        )
    };
    let hours = (warmup_sec.max(0) / 3600) as f64;
    Some((first + per_hour * hours).min(final_value))
}

/// variable2 描述：每 X% 固定效率 → 额外 Y%，最多 Z%。
fn station_scaled_bonus(description: &str, base_bonus: f64) -> Option<f64> {
    let every = description.find('每')?;
    let percentages = parse_percent_values(&description[every..]);
    let step = percentages.first().copied()?;
    let add = percentages.get(1).copied()?;
    let cap = percentages.get(2).copied().unwrap_or(f64::INFINITY);
    if step <= 0.0 || add <= 0.0 {
        return None;
    }
    if base_bonus <= 0.0 {
        return Some(0.0);
    }
    // 容差避免 0.15 / 0.05 的 IEEE754 商落在 2.999… 而少算一档。
    Some(((base_bonus / step + 1e-9).floor() * add).min(cap))
}
/// 设施计数上下文（全基建口径）。
struct FacilityCounts {
    power: i64,
    trading: i64,
    members: i64,
}

/// 「每 N 个…」的步长：只在「每 / 每有 / 每个」之后紧邻处取数，避免把句末的百分比数值当成步长。
fn count_step(description: &str) -> i64 {
    let Some(start) = description.find('每') else {
        return 1;
    };
    let mut rest = &description[start + '每'.len_utf8()..];
    rest = rest.strip_prefix('有').unwrap_or(rest);
    rest = rest.strip_prefix('个').unwrap_or(rest);
    rest = rest.trim_start();
    if let Some(after) = rest.strip_prefix("<@cc.vup>") {
        if let Some(end) = after.find("</>") {
            if let Ok(step) = after[..end].trim().parse::<i64>() {
                return step.max(1);
            }
        }
        return 1;
    }
    let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    digits.parse::<i64>().map(|step| step.max(1)).unwrap_or(1)
}

/// 设施数量类技能的取值；`None` 表示判断不出设施口径（整间跳过，保留官方值）。
fn facility_count_value(description: &str, counts: &FacilityCounts) -> Option<f64> {
    let (count, anchor) = if let Some(pos) = description.find("发电站") {
        (counts.power, pos)
    } else if let Some(pos) = description.find("贸易站") {
        (counts.trading, pos)
    } else if let Some(pos) = description.find("当前制造站内") {
        (counts.members, pos)
    } else {
        return None;
    };
    let Some(percent) = percent_after(description, anchor) else {
        // `manu_prod_spd&manu[000]` 只有归零 + 每名干员仓库容量 +5，没有生产效率。
        return description.contains("仓库容量上限").then_some(0.0);
    };
    let step = count_step(description).max(1);
    Some((count / step).max(0) as f64 * percent)
}

/// 「当前制造站内其他干员提供的生产力全部归零」类技能。
fn zeroes_others(description: &str) -> bool {
    description.contains("其他干员") && description.contains("归零")
}

/// 单个房间的生产系数拆分。
struct RoomSpeed {
    /// 官方 `buff.speed`（`buff.laborSpeed`）的值：基础系数 + 普通生产力 + 设施数量类生产力。
    speed: f64,
    /// 官方 `buff.sSpeed`：只含设施数量类生产力（真实存档 MANUFACTURE slot_5 的 0.75）。
    s_speed: f64,
    /// 官方 `buff.capacity`：干员提供的仓库容量加成（格）。
    capacity: i64,
    /// 本房间是否有「其他干员生产力归零」类技能（对应官方 `flag.ignoreGlobalSpeed = 1`）。
    zeroing: bool,
    /// 贸易站最终 `buff.limit`（静态上限 + 实时效率降上限）。
    trade_limit: Option<i64>,
    /// 贸易站最终 `stockLimit`（动态上限同步写回，最低 1）。
    trade_stock_limit: Option<i64>,
}

/// 四舍五入到 4 位小数（官方数值只有 4 位，写入前取整避免浮点尾巴）。
fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

// 效率按万分位投影，整秒推进后理论上仍落在这个网格。只校正网格附近的
// 浮点误差，保留导入档的额外小数。做差时误差由原始工作量决定。
pub fn stable_points(value: f64, scale: f64) -> f64 {
    let rounded = round4(value);
    if (value - rounded).abs() <= 8.0 * f64::EPSILON * scale.abs().max(value.abs()) {
        rounded
    } else {
        value
    }
}

// 整秒/整份的商也可能因除法偏大一个尾数，如 1700 / 1.36。
pub fn work_ratio(points: f64, unit: f64) -> f64 {
    let ratio = points / unit;
    let nearest = ratio.round();
    if (ratio - nearest).abs() <= f64::EPSILON * ratio.abs().max(1.0) * 8.0 {
        nearest
    } else {
        ratio
    }
}

/// 内容包 `cc.bd.costdrop`：心情上限与当前心情的差值。
fn mood_drop(context: &RoomMemberContext<'_>, inst: i64) -> f64 {
    let current = context
        .mood_by_member
        .get(&inst)
        .copied()
        .unwrap_or(MAX_AP as f64);
    (MAX_AP as f64 - current).max(0.0) / crate::mood::MOOD_AP_PER_POINT as f64
}

/// 单名成员的（设施数量、普通、固定）效率；固定部分用于 variable2 的房间级分母。
fn member_speed_contributions(
    inst: i64,
    buffs: &[ActiveBuff],
    families: &[&str],
    counts: &FacilityCounts,
    pool: &HashMap<String, i64>,
    dorm_levels: i64,
    room_gold: Option<i64>,
    extra_recruit_slots: i64,
    trade_order_limit: i64,
    trade_stock: i64,
    trade_stock_limit: i64,
    manufacture_capacity: i64,
    warmup_sec: i64,
    context: Option<&RoomMemberContext<'_>>,
) -> Option<(f64, f64, f64)> {
    let mut best_facility: HashMap<String, f64> = HashMap::new();
    let mut best_normal: HashMap<String, f64> = HashMap::new();
    let mut best_fixed: HashMap<String, f64> = HashMap::new();
    for buff in buffs.iter().filter(|buff| {
        families
            .iter()
            .any(|family| buff.buff_id.starts_with(family))
    }) {
        if buff.buff_id.starts_with("manu_token_prod_spd")
            && !context.is_some_and(|context| context.elapsed)
        {
            continue;
        }
        let station_scaled = station_scaled_family(&buff.buff_id);
        let capacity_variable =
            buff.buff_id.starts_with("manu_prod_spd_variable") && !station_scaled;
        let trade_limit = trade_limit_speed_family(&buff.buff_id);
        let order_state = buff.buff_id.starts_with("trade_ord_limit_count")
            || buff.buff_id.starts_with("trade_ord_limit_diff");
        let facility = facility_family(&buff.buff_id);
        let group = buff_group_key(&buff.buff_id);
        let desc = buff.description.as_str();
        let outside_gold_formula = group == "manu_prod_spd&trade"
            && context.is_some_and(|context| {
                context.elapsed
                    && context.manufacture_trade_gold_scope
                    && context.formula_type != Some("M_GOLD")
            });
        let elapsed_value = match (context.filter(|context| context.elapsed), group) {
            (Some(context), group) if group.starts_with("train_spd") => {
                // 此路径驱动实际进度，未知或空目标不能保留上一轮的技能速度。
                Some((
                    training_speed_value(buff, context, pool).unwrap_or(0.0),
                    0.0,
                ))
            }
            (Some(context), "manu_prod_spd_train&lv") => Some((
                training_room_speed_value(desc, context.training_room_level?)?,
                0.0,
            )),
            (Some(context), "manu_prod_cost_min") => {
                let duration = context.formula_work_seconds?;
                let threshold = number_after(desc, "达到")?.saturating_mul(3600);
                let value = if duration >= threshold
                    && buff_targets_match(&buff.targets, context.formula_type)
                {
                    percent_after(desc, desc.find("生产力")?)?
                } else {
                    0.0
                };
                Some((value, value))
            }
            (Some(context), "manu_formula_spd_P") => {
                let value = if context.formula_type == Some("M_EXP")
                    && context.manufacture_partner_presence
                    && stationed_name(context, "古米", Some("TRADING"))
                {
                    parse_percent_values(desc).first().copied().unwrap_or(0.0)
                } else {
                    0.0
                };
                Some((value, value))
            }
            (Some(context), "manu_prod_spd&fraction") => {
                Some((manufacture_member_speed_value(desc, context)?, 0.0))
            }
            (Some(context), "manu_token_prod_spd") => {
                let term = description_term_id(desc)?;
                let stationed = context
                    .slots
                    .iter()
                    .filter(|(_, room, _, _)| room == "POWER")
                    .flat_map(|(_, _, _, members)| members)
                    .filter_map(|inst| context.stationed.get(inst));
                let step = number_after(desc, "每有")?.max(1);
                let count = term_count(stationed, context.package, &term);
                let speed = if buff_targets_match(&buff.targets, context.formula_type) {
                    parse_percent_values(desc).first().copied()? * (count / step) as f64
                } else {
                    0.0
                };
                Some((speed, 0.0))
            }
            (Some(context), "manu_prod_spd_addition&cost" | "manu_prod_spd_reduce") => {
                let drop = mood_drop(context, inst);
                let percents = parse_percent_values(desc);
                let base = *percents.first()?;
                let value = if group == "manu_prod_spd_reduce" {
                    let step = number_after(desc, "每有")?.max(1) as f64;
                    base + (drop / step).floor() * percents.get(1)?
                } else if drop > number_after(desc, "大于")? as f64 {
                    base
                } else {
                    0.0
                };
                Some((value, value))
            }
            (Some(context), "manu_skill_spd1") => {
                let value = manufacture_skill_speed_value(desc, context)?;
                Some((value, value))
            }
            (Some(context), "manu_prod_spd_double" | "trade_ord_spd&multiPar") => {
                let value = same_room_named_speed_value(desc, context)?;
                Some((value, value))
            }
            (Some(context), group) => {
                partner_speed_value(group, desc, inst, context).map(|value| (value, value))
            }
            _ => None,
        };
        let (normal_value, fixed_value) = if let Some(value) = elapsed_value {
            value
        } else if station_scaled {
            // 由 station_scaled_room_bonus 统一计算，不能再落入普通百分比求和。
            (0.0, 0.0)
        } else if capacity_variable {
            (
                warehouse_capacity_speed_value(
                    &buff.buff_id,
                    &buff.description,
                    manufacture_capacity,
                )?,
                0.0,
            )
        } else if order_state {
            (
                order_state_speed_value(
                    &buff.buff_id,
                    &buff.description,
                    trade_stock,
                    trade_stock_limit,
                )?,
                0.0,
            )
        } else if trade_limit {
            (
                trade_limit_speed_value(&buff.buff_id, &buff.description, trade_order_limit)?,
                0.0,
            )
        } else if facility {
            (
                if outside_gold_formula {
                    0.0
                } else {
                    facility_count_value(&buff.description, counts)?
                },
                0.0,
            )
        } else if let Some(value) = ramp_speed_value(&buff.description, warmup_sec) {
            (value, value)
        } else if let Some(value) = conditional_speed_value(&buff.description, context) {
            (value, value)
        } else if buff.buff_id.starts_with("hire_spd&clue2") {
            // 此族的「每产生联络次数」只提升特定阵营线索概率；办公室效率仅取前置联络速度。
            let contact_speed = desc.split_once("每产生")?.0;
            if !contact_speed.contains("人脉资源的联络速度") {
                return None;
            }
            let value = parse_percent_values(contact_speed).first().copied()?;
            (value, value)
        } else if count_based(&buff.description) {
            (
                count_scaled_value(
                    &buff.description,
                    pool,
                    dorm_levels,
                    room_gold,
                    extra_recruit_slots,
                    context.is_some_and(|context| context.multi_resource_speed),
                )?,
                0.0,
            )
        } else {
            let value = parse_percent_values(&buff.description).iter().sum::<f64>();
            (value, value)
        };
        let group = group.to_string();
        let formula_matches = context
            .map(|context| buff_targets_match(&buff.targets, context.formula_type))
            .unwrap_or_else(|| buff.targets.is_empty());
        let formula_scope_matches = !context.is_some_and(|context| {
            context.elapsed
                && context.manufacture_formula_speed_scope
                && buff.buff_id.starts_with("manu_formula_spd")
                && !formula_matches
        });
        if !station_scaled {
            let normal_value = if formula_scope_matches { normal_value } else { 0.0 };
            let best = if facility {
                best_facility.entry(group.clone()).or_insert(normal_value)
            } else {
                best_normal.entry(group.clone()).or_insert(normal_value)
            };
            if normal_value > *best {
                *best = normal_value;
            }
        }
        if !station_scaled && !facility && formula_matches {
            let best = best_fixed.entry(group).or_insert(fixed_value);
            if fixed_value > *best {
                *best = fixed_value;
            }
        }
    }
    Some((
        best_facility.values().sum::<f64>(),
        best_normal.values().sum::<f64>(),
        best_fixed.values().sum::<f64>(),
    ))
}

/// variable2 家族的房间级加成。分母只含「固定百分比」口径，且不含设施数量类与 variable2 自身。
fn station_scaled_room_bonus(
    members: &[i64],
    member_fixed: &[f64],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    zeroing: bool,
    zeroers: &[bool],
    context: Option<&RoomMemberContext<'_>>,
) -> Option<f64> {
    let fixed_total: f64 = member_fixed
        .iter()
        .enumerate()
        .filter(|(index, _)| !zeroing || zeroers.get(*index).copied().unwrap_or(false))
        .map(|(_, value)| *value)
        .sum();
    let mut total = 0.0;
    for (index, inst) in members.iter().enumerate() {
        if zeroing && !zeroers.get(index).copied().unwrap_or(false) {
            continue;
        }
        let buffs = active.get(inst)?;
        let mut best: HashMap<String, f64> = HashMap::new();
        for buff in buffs
            .iter()
            .filter(|buff| station_scaled_family(&buff.buff_id))
        {
            if !buff_targets_match(
                &buff.targets,
                context.and_then(|context| context.formula_type),
            ) {
                continue;
            }
            let include_self = buff.buff_id.starts_with("trade_ord_spd_variable2");
            let base = if include_self {
                fixed_total
            } else {
                fixed_total - member_fixed.get(index).copied().unwrap_or(0.0)
            };
            let value = station_scaled_bonus(&buff.description, base)?;
            let group = buff_group_key(&buff.buff_id).to_string();
            let best = best.entry(group).or_insert(0.0);
            if value > *best {
                *best = value;
            }
        }
        total += best.values().sum::<f64>();
    }
    Some(total)
}

/// 单个房间的生产系数；`None` 表示出现无法求值的技能族或缺少技能数据（整间跳过）。
#[allow(clippy::too_many_arguments)]
fn speed_from_active(
    members: &[i64],
    families: &[&str],
    base: f64,
    active: &HashMap<i64, Vec<ActiveBuff>>,
    pool: &HashMap<String, i64>,
    dorm_levels: i64,
    room_gold: Option<i64>,
    facility: &FacilityCounts,
    extra_recruit_slots: i64,
    trade_order_limit: i64,
    trade_stock: i64,
    trade_stock_limit: i64,
    warmup_secs: &HashMap<i64, i64>,
    central_bonus: f64,
    abyssal_bonus: f64,
    context: Option<&RoomMemberContext<'_>>,
) -> Option<RoomSpeed> {
    let manufacture_capacity = manufacture_capacity_bonus(members, active, pool, context)?;

    // 第一遍：先确认房间里有没有归零技能（它会影响所有非持有者的普通生产力）。
    let mut zeroing = false;
    let mut zeroers: Vec<bool> = Vec::with_capacity(members.len());
    for inst in members {
        let buffs = active.get(inst)?;
        let is_zeroer = buffs.iter().any(|buff| {
            families
                .iter()
                .any(|family| buff.buff_id.starts_with(family))
                && zeroes_others(&buff.description)
        });
        zeroing |= is_zeroer;
        zeroers.push(is_zeroer);
    }

    // 第二遍：先算普通贡献与固定效率分母；市井之道据此降上限，再按最终上限重算变量效率。
    let mut contributions = Vec::with_capacity(members.len());
    for inst in members {
        let buffs = active.get(inst)?;
        contributions.push(member_speed_contributions(
            *inst,
            buffs,
            families,
            facility,
            pool,
            dorm_levels,
            room_gold,
            extra_recruit_slots,
            trade_order_limit,
            trade_stock,
            trade_stock_limit,
            manufacture_capacity,
            warmup_secs.get(inst).copied().unwrap_or(0),
            context,
        )?);
    }
    let trade_room = families.iter().any(|family| *family == "trade_ord_spd");
    let mut member_fixed: Vec<f64> = contributions.iter().map(|(_, _, fixed)| *fixed).collect();
    let limit_delta = if trade_room {
        trade_order_limit_delta(members, &member_fixed, active)?
    } else {
        0
    };
    let effective_trade_limit = trade_order_limit.saturating_add(limit_delta);
    let effective_stock_limit = if trade_room {
        trade_stock_limit.saturating_add(limit_delta).max(1)
    } else {
        trade_stock_limit
    };
    if limit_delta != 0 {
        for (index, inst) in members.iter().enumerate() {
            let buffs = active.get(inst)?;
            contributions[index] = member_speed_contributions(
                *inst,
                buffs,
                families,
                facility,
                pool,
                dorm_levels,
                room_gold,
                extra_recruit_slots,
                effective_trade_limit,
                trade_stock,
                effective_stock_limit,
                manufacture_capacity,
                warmup_secs.get(inst).copied().unwrap_or(0),
                context,
            )?;
        }
        member_fixed = contributions.iter().map(|(_, _, fixed)| *fixed).collect();
    }

    let mut facility_total = 0.0;
    let mut normal_total = 0.0;
    for (index, (facility_value, normal_value, _)) in contributions.iter().enumerate() {
        facility_total += *facility_value;
        if !zeroing || zeroers[index] {
            normal_total += *normal_value;
        }
    }
    // 集群狩猎优先于配合意识，自动化系列的归零优先于集群狩猎。
    if abyssal_bonus > 0.0 && !zeroing {
        normal_total += abyssal_bonus;
    } else {
        normal_total +=
            station_scaled_room_bonus(members, &member_fixed, active, zeroing, &zeroers, context)?;
    }
    Some(RoomSpeed {
        speed: round4(base + normal_total + facility_total + central_bonus),
        s_speed: round4(facility_total),
        capacity: manufacture_capacity,
        zeroing,
        trade_limit: trade_room.then_some(effective_trade_limit),
        trade_stock_limit: trade_room.then_some(effective_stock_limit),
    })
}
/// 换班热路径入口：复用 `recompute_char_scales` 已经解析好的在岗干员与激活技能，
/// 避免为投影再解析一遍 `troop.chars` / 技能表。`pool` 是资源点消费端的输入（全基建口径）。
pub(crate) fn write_from_active(
    state: &mut PlayerState,
    slots: &[(String, String, i64, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    pool: &HashMap<String, i64>,
    package: Option<&Package>,
    char_ids: &HashMap<i64, String>,
    control: Option<&crate::mood::ControlProjection>,
) -> Result<usize, RuleError> {
    // 首次 elapsed WAL 写入游标前仍须按旧规则投影，历史记录重放不变。
    let elapsed = crate::accrue::building_clock(state).is_some();
    let hire_tired_work = crate::accrue::hire_tired_work_enabled(state);
    let trade_partner_presence = trade_partner_presence_enabled(state);
    let manufacture_trade_gold_scope = manufacture_trade_gold_scope_enabled(state);
    let manufacture_formula_speed_scope = manufacture_formula_speed_scope_enabled(state);
    let manufacture_partner_presence =
        crate::ext::ext_get_i64(state, &["building", "manufacturePartnerPresence"]).is_some();
    let power_links = package
        .filter(|_| elapsed)
        .map(|package| power_links(slots, active, char_ids, package))
        .unwrap_or_default();
    let abyssal = control
        .filter(|_| {
            elapsed || crate::mood::control_static_skill_scope_enabled(state)
        })
        .and_then(|projection| projection.abyssal_manufacture)
        .and_then(|(per, cap)| {
            let package = package?;
            let names = term_member_names(package, "cc.g.abyssal");
            let matches = slots
                .iter()
                .filter(|(_, room, _, _)| room == "MANUFACTURE")
                .flat_map(|(_, _, _, members)| members)
                .filter_map(|inst| char_ids.get(inst))
                .filter(|id| {
                    character_name(package, id)
                        .is_some_and(|name| names.iter().any(|known| known == name))
                })
                .count();
            Some((per * matches as f64, cap, names))
        });
    let training_helpers: HashSet<_> = if elapsed {
        slots
            .iter()
            .filter(|(_, room, _, _)| room == "TRAINING")
            .filter_map(|(slot, _, _, members)| training_assistant(state, slot, members))
            .collect()
    } else {
        HashSet::new()
    };
    let training_room_level = if elapsed {
        let mut training = slots.iter().filter(|(_, room, _, _)| room == "TRAINING");
        match (training.next(), training.next()) {
            (None, _) => Some(0),
            (Some((slot, _, _, _)), None) => state
                .get_i64(&["building", "roomSlots", slot, "level"])
                .filter(|level| *level > 0),
            _ => None,
        }
    } else {
        None
    };
    let dorm_levels = dorm_level_total(slots);
    let extra_recruit_slots = crate::resource_points::extra_recruit_slots(slots);
    let gold = package.map(|package| gold_context(state, package, slots, active, char_ids));
    let power_rooms = slots
        .iter()
        .filter(|(_, room_type, _, _)| room_type == "POWER")
        .count() as i64
        + control.map_or(0, |projection| projection.extra_power_facilities)
        + power_links.extra_facilities;
    let trading_rooms = slots
        .iter()
        .filter(|(_, room_type, _, _)| room_type == "TRADING")
        .count() as i64;
    let meeting_level_sum = slots
        .iter()
        .filter(|(_, room_type, _, _)| room_type == "MEETING")
        .map(|(_, _, level, _)| *level)
        .sum();
    let formula_type_count = package
        .map(|package| {
            let mut types = HashSet::new();
            for (slot, room_type, _, _) in slots {
                if room_type != "MANUFACTURE" {
                    continue;
                }
                if let Some(formula_id) =
                    state.get_str(&["building", "rooms", "MANUFACTURE", slot, "formulaId"])
                {
                    if let Some(buff_type) = formula_buff_type(package, &formula_id) {
                        types.insert(buff_type);
                    }
                }
            }
            types.len() as i64
        })
        .unwrap_or(0);
    let mut written = 0;
    for (room, field, families, default_base, per_member) in ROOM_SPEEDS {
        let Some(room_slots) = state.object_keys(&["building", "rooms", room]) else {
            continue;
        };
        for slot in room_slots {
            let members: &[i64] = slots
                .iter()
                .find(|(slot_id, room_type, _, _)| slot_id == &slot && room_type == room)
                .map(|(_, _, _, members)| members.as_slice())
                .unwrap_or(&[]);
            let elapsed_training = elapsed && room == "TRAINING";
            let reset_production = matches!(room, "MANUFACTURE" | "TRADING" | "POWER")
                && crate::trading::production_idle_enabled(state);
            if members.is_empty() && !elapsed_training && !reset_production {
                continue;
            }
            let assistant = if elapsed_training {
                if !state
                    .get_i64(&["building", "roomSlots", &slot, "level"])
                    .is_some_and(|level| level > 0)
                {
                    continue;
                }
                training_assistant(state, &slot, members).filter(|inst| {
                    active.contains_key(inst)
                        && read_building_ap(state, &inst.to_string()).unwrap_or(1.0) > 0.0
                })
            } else {
                None
            };
            let training_target = if elapsed_training && assistant.is_some() {
                package.and_then(|package| training_target(state, package, &slot, members))
            } else {
                None
            };
            let speed_members = if elapsed_training {
                assistant.as_slice()
            } else {
                members
            };
            let room_chars: Vec<String> = members
                .iter()
                .filter_map(|inst| char_ids.get(inst).cloned())
                .collect();
            let mood_by_member = members
                .iter()
                .map(|inst| {
                    (
                        *inst,
                        state
                            .get_f64(&["building", "chars", &inst.to_string(), "ap"])
                            .unwrap_or(MAX_AP as f64),
                    )
                })
                .collect();
            let working_room_chars: Vec<String> = members
                .iter()
                .filter(|inst| read_building_ap(state, &inst.to_string()).unwrap_or(1.0) > 0.0)
                .filter_map(|inst| char_ids.get(inst).cloned())
                .collect();
            let room_formula_type = if room == "MANUFACTURE" {
                package.and_then(|package| {
                    state
                        .get_str(&["building", "rooms", room, &slot, "formulaId"])
                        .and_then(|formula_id| formula_buff_type(package, &formula_id))
                })
            } else {
                None
            };
            let formula_work_seconds = if elapsed && room == "MANUFACTURE" {
                state
                    .get_str(&["building", "rooms", room, &slot, "formulaId"])
                    .and_then(|id| {
                        package
                            .and_then(|package| {
                                package.record(dtnext_rules_core::tables::BUILDING_TABLE, "ManufactFormulas", &id)
                            })
                            .and_then(|formula| formula.i64("CostPoint"))
                    })
            } else {
                None
            };
            let trade_order_limit = if room == "TRADING" {
                state
                    .get_i64(&["building", "rooms", "TRADING", &slot, "buff", "limit"])
                    .unwrap_or(0)
            } else {
                0
            };
            let trade_stock = if room == "TRADING" {
                state
                    .array_len(&["building", "rooms", "TRADING", &slot, "stock"])
                    .unwrap_or(0) as i64
            } else {
                0
            };
            let trade_stock_limit = if room == "TRADING" {
                state
                    .get_i64(&["building", "rooms", "TRADING", &slot, "stockLimit"])
                    .unwrap_or(1)
                    .max(1)
            } else {
                1
            };
            let labor_capacity = state
                .get_i64(&["building", "status", "labor", "maxValue"])
                .unwrap_or(0);
            let warmup_secs: HashMap<i64, i64> = members
                .iter()
                .map(|inst| {
                    let key = inst.to_string();
                    (
                        *inst,
                        state
                            .get_i64(&["building", "chars", &key, "warmupSec"])
                            .unwrap_or(0),
                    )
                })
                .collect();
            let member_context = package.map(|package| RoomMemberContext {
                room_chars: &room_chars,
                mood_by_member: &mood_by_member,
                working_room_chars: &working_room_chars,
                stationed: char_ids,
                slots,
                package,
                elapsed,
                activity_room_exclusion:
                    crate::building_skills::activity_room_exclusion_enabled(state),
                multi_resource_speed: multi_resource_speed_enabled(state),
                manufacture_trade_gold_scope,
                manufacture_formula_speed_scope,
                trade_partner_presence,
                manufacture_partner_presence,
                meeting_level_sum,
                training_room_level,
                formula_work_seconds,
                formula_type_count,
                formula_type: room_formula_type.as_deref(),
                labor_capacity,
                room_members: members,
                active,
                training_target,
                training_helpers: &training_helpers,
            });
            let gold_formula = room_formula_type.as_deref() == Some("M_GOLD");
            let local = control
                .and_then(|projection| projection.room_products.get(&slot))
                .copied()
                .unwrap_or_default();
            let central_bonus = control
                .map(|projection| match room {
                    "MANUFACTURE" => {
                        projection.manufacture_speed
                            + if gold_formula {
                                projection.manufacture_gold_speed
                            } else {
                                0.0
                            }
                    }
                    "TRADING" => projection.trading_speed,
                    "HIRE" => projection.hire_speed,
                    "TRAINING" => projection.training_speed,
                    _ => 0.0,
                })
                .unwrap_or(0.0)
                + local.speed
                + match room_formula_type.as_deref() {
                    Some("M_EXP") => local.experience_speed,
                    Some("M_GOLD") => local.gold_speed,
                    _ => 0.0,
                };
            let power_bonus = if room == "MANUFACTURE" {
                package.map_or(0.0, |package| {
                    power_links
                        .manufacture_speed
                        .iter()
                        .filter(|(name, _)| {
                            named_member_count(&room_chars, package, &[*name]).unwrap_or(0) > 0
                        })
                        .map(|(_, bonus)| *bonus)
                        .sum()
                })
            } else {
                0.0
            };
            // 基础系数：制造/贸易按在岗人数各加一次，其余房间每间只加一次（有在岗才加）。
            let basic = package
                .and_then(|package| basic_speed_buff(package, room))
                .unwrap_or(default_base);
            // 训练位不提供基础加成；现代训练按实际非涣散协助位计算。
            // 发电站与现代办公室只为非涣散干员提供基础加成。
            let no_active_basic_worker = working_room_chars.is_empty()
                && ((elapsed && room == "POWER") || (hire_tired_work && room == "HIRE"));
            let base = if speed_members.is_empty() || no_active_basic_worker {
                0.0
            } else if per_member && reset_production {
                basic * working_room_chars.len() as f64
            } else if per_member {
                basic * speed_members.len() as f64
            } else {
                basic
            };
            let room_gold = gold.as_ref().map(|gold| gold.lines_for_slot(&slot));
            let facility = FacilityCounts {
                power: power_rooms,
                trading: trading_rooms,
                members: members.len() as i64,
            };
            let abyssal_bonus = if room == "MANUFACTURE" {
                abyssal
                    .as_ref()
                    .and_then(|(per, cap, names)| {
                        let count = named_member_count(&room_chars, package?, names)?;
                        Some((per * count as f64).min(*cap))
                    })
                    .unwrap_or(0.0)
            } else {
                0.0
            };
            let Some(mut outcome) = speed_from_active(
                speed_members,
                families,
                base,
                active,
                pool,
                dorm_levels,
                room_gold,
                &facility,
                extra_recruit_slots,
                trade_order_limit,
                trade_stock,
                trade_stock_limit,
                &warmup_secs,
                central_bonus + power_bonus,
                abyssal_bonus,
                member_context.as_ref(),
            ) else {
                continue;
            };
            if room == "HIRE" {
                if let Some((threshold, bonus)) = control.and_then(|p| p.hire_threshold_bonus) {
                    if round4(outcome.speed - central_bonus) < threshold {
                        outcome.speed = round4(outcome.speed + bonus);
                    }
                }
            }
            let current = state
                .get(&["building", "rooms", room, &slot, "buff", field])
                .and_then(|value| value.as_f64());
            let speed_changed = match current {
                Some(current) => (current - outcome.speed).abs() > 1e-9,
                None => true,
            };
            if speed_changed {
                state.set_value(
                    &["building", "rooms", room, &slot, "buff", field],
                    Value::from(outcome.speed),
                )?;
                written += 1;
            }
            if room == "TRADING" {
                if let Some(limit) = outcome.trade_limit {
                    let current =
                        state.get_i64(&["building", "rooms", "TRADING", &slot, "buff", "limit"]);
                    if current != Some(limit) {
                        state.set_i64(
                            &["building", "rooms", "TRADING", &slot, "buff", "limit"],
                            limit,
                        )?;
                        written += 1;
                    }
                }
                if let Some(stock_limit) = outcome.trade_stock_limit {
                    let current =
                        state.get_i64(&["building", "rooms", "TRADING", &slot, "stockLimit"]);
                    if current != Some(stock_limit) {
                        state.set_i64(
                            &["building", "rooms", "TRADING", &slot, "stockLimit"],
                            stock_limit,
                        )?;
                        written += 1;
                    }
                }
            }
            if room == "MANUFACTURE" {
                // 官方把干员仓库容量加成单独放在 buff.capacity。
                let capacity =
                    state.get_i64(&["building", "rooms", room, &slot, "buff", "capacity"]);
                let capacity_changed = match capacity {
                    Some(current) => current != outcome.capacity,
                    None => outcome.capacity != 0,
                };
                if capacity_changed {
                    state.set_i64(
                        &["building", "rooms", room, &slot, "buff", "capacity"],
                        outcome.capacity,
                    )?;
                    written += 1;
                }
                // 官方把设施数量类生产力单独放在 sSpeed，并把归零状态放在 flag.ignoreGlobalSpeed。
                let s_speed = state
                    .get(&["building", "rooms", room, &slot, "buff", "sSpeed"])
                    .and_then(|value| value.as_f64());
                if s_speed.is_some_and(|current| (current - outcome.s_speed).abs() > 1e-9) {
                    state.set_value(
                        &["building", "rooms", room, &slot, "buff", "sSpeed"],
                        Value::from(outcome.s_speed),
                    )?;
                    written += 1;
                }
                let ignore = state
                    .get(&[
                        "building",
                        "rooms",
                        room,
                        &slot,
                        "buff",
                        "flag",
                        "ignoreGlobalSpeed",
                    ])
                    .and_then(|value| value.as_i64())
                    .unwrap_or(0);
                let wanted = i64::from(outcome.zeroing);
                // 只在有归零技能时写 1，或在官方值为 1 而技能已不存在时写 0，避免把官方省略的键凭空造出来。
                if (wanted == 1 && ignore != 1) || (wanted == 0 && ignore == 1) {
                    state.set_value(
                        &[
                            "building",
                            "rooms",
                            room,
                            &slot,
                            "buff",
                            "flag",
                            "ignoreGlobalSpeed",
                        ],
                        Value::from(wanted),
                    )?;
                    written += 1;
                }
            }
        }
    }
    Ok(written)
}

/// 独立入口（测试/工具用）：自行解析在岗干员技能后重算所有产出房间的生产系数。
/// 该入口不重建中枢投影；换班热路径由 `mood::recompute_char_scales` 传入，确保中枢系数已回灌。
pub fn apply_room_speed_projection(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<usize, RuleError> {
    let Some(package) = package else {
        return Ok(0);
    };
    let slots = room_slots_of(state);
    let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
    let mut char_ids: HashMap<i64, String> = HashMap::new();
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    for (_, room, _, members) in &slots {
        for inst in members {
            if active.contains_key(inst) {
                continue;
            }
            let key = inst.to_string();
            let Some(char_id) = state.get_str(&["troop", "chars", &key, "charId"]) else {
                continue;
            };
            let level = state
                .get_i64(&["troop", "chars", &key, "level"])
                .unwrap_or(1);
            let phase = state
                .get_i64(&["troop", "chars", &key, "evolvePhase"])
                .unwrap_or(0);
            let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
            active.insert(
                *inst,
                active_buffs_with_slot_selection(
                    package,
                    &char_id,
                    level,
                    phase,
                    room,
                    ap <= 0.0,
                    highest_per_slot,
                ),
            );
            char_ids.insert(*inst, char_id);
        }
    }
    let pool =
        crate::resource_points::resource_pool_from_active(state, &slots, &active, Some(package))?;
    write_from_active(
        state,
        &slots,
        &active,
        &pool,
        Some(package),
        &char_ids,
        None,
    )
}
