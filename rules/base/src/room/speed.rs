//! 官服贸易站 slot_14 的加成为 0.90 + 3 × 0.01，训练室 slot_13 为 0.60 + 0.05。
//! 条件技能无法求值时保留整间房的原值，以免用部分结果覆盖导入数据。

mod capacity;
mod conditions;
mod efficiency;
mod gold;
mod manufacture;
mod power;
mod projection;
mod trade;
mod training;

use capacity::{largest_sum, skill_count_bound, skill_counts};
pub use capacity::manufacture_capacity_bonus_bound;
use conditions::stationed_name;
pub(crate) use conditions::{capped_stationed_count, room_name_to_type};
use efficiency::RoomEfficiency;
use gold::{
    durin_provider_lines, gold_context, gold_line_provider_value, gold_line_value, GoldContext,
};
use power::{power_links, PowerLinks};
pub(crate) use power::{control_power_bonus, power_room_count};
use training::{training_assistant, training_target, TrainingTarget};
pub(crate) use training::training_mood_cost;

use crate::timeline::ActivationFlag;
use crate::room::{RoomSlot, DORMITORY_ROOM};
use crate::specialization::seat_path;
use std::collections::{BTreeMap, HashMap, HashSet};
use dtnext_rules_core::character::{char_row, ProfileRow};
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use dtnext_rules_core::prelude::*;
use crate::skill_text::{
    character_name, first_signed_number, keyword_after, keyword_texts, number_after, room_has_name,
    term_member_names,
};
use crate::skills::{
    Operator, buff_group_key, ActiveBuff,
};
use crate::mood::{parse_percent_values, MAX_AP};

pub use manufacture::{
    conditioned_manufacture_opening_base, manufacture_speed_ceiling, GoldCrewBound,
    ManufactureSpeedCeiling, MixedManufactureRate,
};
pub(crate) use projection::write_from_active;
pub use trade::{conditioned_trade_opening_base, trade_opening_base_with_required_center};
pub(crate) use trade::{long_order_rate_bound, TradeRates};

pub const MANUFACTURE_PARTNER_PRESENCE: ActivationFlag =
    ActivationFlag(&["building", "manufacturePartnerPresence"]);
pub const TRADE_PARTNER_PRESENCE: ActivationFlag = ActivationFlag(&["building", "tradePartnerPresence"]);
const TRADE_GOLD_LINE_GLOBAL: &[&str] = &["building", "tradeGoldLineGlobalAt"];
const MULTI_RESOURCE_SPEED: &[&str] = &["building", "multiResourceSpeedSince"];
const MANUFACTURE_TRADE_GOLD_SCOPE: &[&str] = &["building", "manufactureTradeGoldScopeSince"];
const MANUFACTURE_FORMULA_SPEED_SCOPE: &[&str] = &["building", "manufactureFormulaSpeedScopeSince"];

activation_switch!(MULTI_RESOURCE_SPEED, multi_resource_speed_enabled, enable_multi_resource_speed);

activation_switch!(
    MANUFACTURE_TRADE_GOLD_SCOPE,
    manufacture_trade_gold_scope_enabled,
    enable_manufacture_trade_gold_scope,
);

activation_switch!(
    MANUFACTURE_FORMULA_SPEED_SCOPE,
    manufacture_formula_speed_scope_enabled,
    enable_manufacture_formula_speed_scope,
);

// 自版本 28 起，贸易站共享产线加成，提供方不消费自身产线。
activation_switch!(TRADE_GOLD_LINE_GLOBAL, trade_gold_line_global_enabled, enable_trade_gold_line_global);

/// 官服制造站 slot_25 的 0.78 含贵金属加成 0.30。
const ROOM_SPEEDS: [(&str, &str, &[&str], bool); 5] = [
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
        true,
    ),
    (
        "POWER",
        "laborSpeed",
        &["power_rec_spd", "power_rec_rhine", "power_rec_drone"],
        false,
    ),
    ("HIRE", "speed", &["hire_spd"], false),
    ("TRAINING", "speed", &["train_spd"], false),
];

fn room_bean(room: &str) -> Option<&'static str> {
    Some(match room {
        "MANUFACTURE" => "ManufactData",
        "TRADING" => "TradingData",
        "POWER" => "PowerData",
        "HIRE" => "HireData",
        "MEETING" => "MeetingData",
        "TRAINING" => "TrainingData",
        _ => return None,
    })
}

pub(crate) fn basic_speed_buff(package: &Package, room: &str) -> Option<f64> {
    use crate::trading::BUILDING_TABLE;
    let root = package.root(BUILDING_TABLE)?;
    let bean = room_bean(room)?;
    root.table(bean)?.f32("BasicSpeedBuff").filter(|&value| value.is_finite() && value >= 0.0).map(f64::from)
}

fn count_based(description: &str) -> bool {
    if !description.contains("每") {
        return false;
    }
    ["间", "条", "名", "个", "级", "点", "层", "瓶"]
        .iter()
        .any(|needle| description.contains(needle))
}

fn resource_scaled_bonus(
    description: &str,
    pool: &HashMap<String, i64>,
    multi_resource: bool,
) -> Option<f64> {
    let (base, rest) = description.split_once('每')?;
    let mut bonus = if multi_resource { percent_before(base, base.len()) } else { 0.0 };
    let mut matched = false;
    for clause in rest.splitn(if multi_resource { usize::MAX } else { 1 }, '每') {
        let clause = clause.strip_prefix('有').unwrap_or(clause).trim_start();
        let (step, tail) = if clause.starts_with("<@cc.vup>") {
            let (raw, tail) = vup_value(clause)?;
            (raw.trim().parse::<f64>().ok()?, tail)
        } else {
            let end = clause.bytes().take_while(|byte| byte.is_ascii_digit() || *byte == b'.').count();
            if end == 0 {
                continue;
            }
            (clause[..end].parse().ok()?, &clause[end..])
        };
        if let Some((_, value)) = crate::resource_points::scaled_bonus(tail, pool, step, !multi_resource) {
            if !multi_resource {
                return Some(value);
            }
            matched = true;
            bonus += value;
        }
    }
    matched.then_some(bonus)
}

/// 计数型技能的取值：返回 `None` 表示本族无法求值（整间跳过）。
fn count_scaled_value(
    description: &str,
    pool: &HashMap<String, i64>,
    dorm_level_total: i64,
    gold_lines: i64,
    extra_recruit_slots: i64,
    multi_resource_speed: bool,
) -> Option<f64> {
    if let Some(anchor) = description.find("每间宿舍每级") {
        let base = percent_before(description, anchor);
        return Some(base + percent_after(description, anchor)? * dorm_level_total as f64);
    }
    if description.contains("赤金生产线") {
        return Some(gold_line_value(description, gold_lines));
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
    resource_scaled_bonus(description, pool, multi_resource_speed)
}

fn unique_control(slots: &[RoomSlot]) -> Option<&RoomSlot> {
    let mut centers = slots.iter().filter(|slot| slot.room_type == "CONTROL");
    let center = centers.next()?;
    centers.next().is_none().then_some(center)
}

fn previous_control_team<'a>(
    package: &Package, slots: &'a [RoomSlot], slot: &str, chosen: &[i64],
) -> Option<&'a [i64]> {
    let center = unique_control(slots)?;
    let cap = usize::try_from(crate::room_capacity(package, "CONTROL", center.level)?).ok()?;
    if center.slot_id != slot || chosen.len() > cap || center.members.len() > cap {
        return None;
    }
    Some(&center.members)
}

/// 全宿舍等级和（`每间宿舍每级 +M%` 口径；官方对空宿舍也计等级）。
fn dorm_level_total(slots: &[RoomSlot]) -> i64 {
    slots
        .iter()
        .filter(|slot| slot.room_type == "DORMITORY")
        .map(|slot| slot.level)
        .sum()
}

/// `idx` 之前最后一个带 `%` 的数值（小数）；描述里常写成「基础 +5%，每…额外 +15%」。
fn percent_before(description: &str, idx: usize) -> f64 {
    parse_percent_values(&description[..idx])
        .last()
        .copied()
        .unwrap_or(0.0)
}

fn percent_after(description: &str, idx: usize) -> Option<f64> {
    parse_percent_values(&description[idx..]).into_iter().next()
}

/// 从已识别的加成句段读取紧邻的数值，不跨到其他效果取数。
fn vup_value(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix("<@cc.vup>")?.split_once("</>")
}

fn kw_value(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix("<@cc.kw>")?.split_once("</>")
}

fn positive_units(value: &str) -> Option<i64> {
    if !value.bytes().all(|byte| byte.is_ascii_digit()) { return None }
    value.parse::<i64>().ok().filter(|&units| units > 0)
}

fn positive_percent(value: &str) -> Option<f64> {
    let value = value.strip_suffix('%')?.parse::<f64>().ok()?;
    (value.is_finite() && value > 0.0).then_some(value / 100.0)
}

fn drone_capacity_speed(description: &str, capacity: i64) -> Option<f64> {
    let (step, text) = vup_value(description.strip_prefix("进驻发电站时，每")?)?;
    let (per, text) = vup_value(text.strip_prefix("架无人机上限")?)?;
    let (cap, "）") = vup_value(text.strip_prefix("无人机充能速度（最多")?)? else { return None };
    Some(((capacity.max(0) / positive_units(step)?) as f64 * positive_percent(per)?).min(positive_percent(cap)?))
}

fn trading_partner_formula_speed(
    buff: &ActiveBuff, context: &RoomMemberContext<'_>,
) -> Option<f64> {
    let (name, text) = kw_value(buff.description.strip_prefix("进驻制造站时，若")?)?;
    let (formula, text) = kw_value(text.strip_prefix("在贸易站，则")?)?;
    let (rate, "") = vup_value(text.strip_prefix("类配方的生产力")?)? else { return None };
    if [name, formula].iter().any(|text| text.is_empty() || text.contains(['<', '>']))
        || buff.targets.is_empty()
    {
        return None;
    }
    let value = positive_percent(rate)?;
    let active = buff_targets_match(&buff.targets, context.formula_type)
        && context.manufacture_partner_presence && stationed_name(context, name, Some("TRADING"));
    Some(if active { value } else { 0.0 })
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

pub(crate) fn formula_buff_type(package: &Package, formula_id: &str) -> Option<String> {
    package
        .record(dtnext_rules_core::tables::BUILDING_TABLE, "ManufactFormulas", formula_id)
        .and_then(|record| record.str("BuffType").map(str::to_string))
}

fn stationed_term_count_scoped(
    slots: &[RoomSlot],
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
        .filter(|slot| slot.room_type != "PRIVATE")
        .flat_map(|slot| &slot.members)
        .filter(|inst| seen.insert(**inst))
        .filter_map(|inst| char_ids.get(inst));
    term_count(stationed, package, term_id)
}

struct RoomMemberContext<'a> {
    room_chars: &'a [String],
    mood_by_member: &'a HashMap<i64, f64>,
    working_room_chars: &'a [String],
    stationed: &'a HashMap<i64, String>,
    slots: &'a [RoomSlot],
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
    formula_type: Option<&'a str>,
    labor_capacity: i64,
    room_members: &'a [i64],
    active: &'a HashMap<i64, Vec<ActiveBuff>>,
    training_target: Option<TrainingTarget>,
    training_helpers: &'a HashSet<i64>,
}

pub(crate) fn description_term_id(description: &str) -> Option<&str> {
    description_cc_tag(description).filter(|term| {
        term.starts_with("cc.g.") || term.starts_with("cc.tag.") || term.starts_with("cc.nation.")
    })
}

fn description_cc_tag(description: &str) -> Option<&str> {
    let start = description.find("<$cc.")? + 2;
    description[start..].split_once('>').map(|(term, _)| term)
}

fn manufacture_term_effect(description: &str) -> Option<(&str, &str)> {
    let rest = description.strip_prefix("进驻制造站时，当前制造站内每个<$")?;
    let (term, rest) = rest.split_once("><@cc.kw>")?;
    let (label, effect) = rest.split_once("</></>")?;
    (!label.is_empty() && !label.contains('<')).then_some((term, effect))
}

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

fn has_standard_conversion(context: &RoomMemberContext<'_>) -> bool {
    context.room_members.iter().any(|inst| {
        context.active.get(inst).is_some_and(|buffs| {
            buffs
                .iter()
                .any(|buff| buff.buff_id.starts_with("manu_skill_change"))
        })
    })
}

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
    if description_term_id(description) != Some(term) || names.is_empty() {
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

fn facility_family(buff_id: &str) -> bool {
    buff_id.starts_with("manu_prod_spd&power")
        || buff_id.starts_with("manu_prod_spd&manu")
        || buff_id.starts_with("manu_prod_spd&trade")
}

/// variable2 家族：分母来自房间成员固定效率，由房间级单独汇总，避免逐干员重复计。
fn station_scaled_family(buff_id: &str) -> bool {
    buff_id.starts_with("manu_prod_spd_variable2") || buff_id.starts_with("trade_ord_spd_variable2")
}

fn trade_limit_speed_family(buff_id: &str) -> bool {
    buff_id.starts_with("trade_ord_spd_variable") && !buff_id.starts_with("trade_ord_spd_variable2")
}

/// 配方 targets 与当前制造配方匹配；空 targets 表示不限。
pub(crate) fn buff_targets_match(targets: &[String], formula_type: Option<&str>) -> bool {
    if targets.is_empty() {
        return true;
    }
    let formula_type = some_or!(formula_type, return false);
    fn suffix(value: &str) -> &str {
        value.split_once('_').map(|(_, tail)| tail).unwrap_or(value)
    }
    targets
        .iter()
        .any(|target| target == formula_type || suffix(target) == suffix(formula_type))
}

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
        let step = some_or!(parse_percent_values(&buff.description).first().copied(), continue);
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

fn trade_order_limit_delta(
    members: &[i64],
    member_fixed: &[f64],
    station_bonus: f64,
    active: &HashMap<i64, Vec<ActiveBuff>>,
) -> Option<i64> {
    // cc.t.strong2：天道酬勤与第三名干员叠加后的效率也参与市井之道。
    let fixed_total = member_fixed.iter().sum::<f64>() + station_bonus;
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

/// 按 buff.limit 的增量计算，不能用整站的 stockLimit。
fn trade_limit_speed_value(buff_id: &str, description: &str, limit: i64) -> Option<f64> {
    let limit = limit.max(0) as f64;
    if limit <= 0.0 {
        return Some(0.0);
    }
    let limit_anchor = description.find("订单上限")?;
    if buff_id.starts_with("trade_ord_spd_variable3") {
        let text = description.strip_prefix("进驻贸易站时，当前贸易站内干员提升的每")?;
        let (step, text) = vup_value(text)?;
        let (per, text) = vup_value(text.strip_prefix("个订单上限，提供")?)?;
        let (cap, "效率") = vup_value(text.strip_prefix("订单获取效率，最多提供")?)? else { return None };
        return Some(((limit / positive_units(step)? as f64).floor() * positive_percent(per)?).min(positive_percent(cap)?));
    }
    let per = percent_after(description, limit_anchor)?;
    Some(limit * per)
}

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
struct FacilityCounts {
    power: i64,
    trading: i64,
    members: i64,
}

/// 「每 N 个…」的步长：只在「每 / 每有 / 每个」之后紧邻处取数，避免把句末的百分比数值当成步长。
fn count_step(description: &str) -> i64 {
    let start = some_or!(description.find('每'), return 1);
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

fn zeroes_others(description: &str) -> bool {
    description.contains("其他干员") && description.contains("归零")
}

struct RoomSpeed {
    speed: f64,
    /// 官方 `buff.sSpeed`：只含设施数量类生产力（真实存档 MANUFACTURE slot_5 的 0.75）。
    s_speed: f64,
    capacity: i64,
    zeroing: bool,
    trade_limit: Option<i64>,
    trade_stock_limit: Option<i64>,
}

pub(crate) fn round4(value: f64) -> f64 {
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
