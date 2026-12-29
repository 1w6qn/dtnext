//! 资源点按产出者所在房间写入 buff.point。跨房间转化按依赖顺序计算，源资源仍可供其他技能使用。

mod ceiling;
mod conversion;
mod supply;

pub(crate) use ceiling::{production_ceiling, ProductionCeiling};
use supply::for_each_producer;
pub use supply::{resource_point_produce, resource_pool_from_active};

use crate::timeline::ActivationFlag;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use dtnext_rules_core::prelude::*;
use super::{ActiveBuff, Operator};
use crate::mood::{read_building_ap, MAX_AP, MOOD_AP_PER_POINT};
use crate::room::RoomSlot;
use super::text::{cc_terms, percentages, skill_values, stat_values, SkillValue};

pub const LOCAL_DORM_POINTS: ActivationFlag = ActivationFlag(&["building", "localDormPointsSince"]);
const FACILITY_LEVEL_SCOPE: &[&str] = &["building", "facilityLevelScopeSince"];

activation_switch!(FACILITY_LEVEL_SCOPE, facility_level_scope_enabled, enable_facility_level_scope);

#[derive(Debug, Clone, Copy)]
struct DormRoom {
    level: i64,
    occupants: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResourcePointCtx {
    /// 全基建宿舍人数，限定「该宿舍」的技能另算。
    pub dorm_occupants: i64,
    /// 未启用本房计算时，旧存档按有人宿舍等级之和结算。
    pub dorm_level_sum: i64,
    /// 除通道/电梯外每间设施等级之和（`manu_constrLv` 工程机器人口径）。
    pub facility_level_sum: i64,
    pub control_factions: HashMap<String, i64>,
    pub external_factions: HashMap<String, i64>,
    pub work_tag_counts: HashMap<String, i64>,
    pub extra_recruit_slots: i64,
}

fn ctx_from_slots(
    state: &mut PlayerState,
    slots: &[RoomSlot],
    exclude_private_facility_level: bool,
) -> ResourcePointCtx {
    let mut ctx = ResourcePointCtx {
        extra_recruit_slots: extra_recruit_slots(state, slots),
        ..ResourcePointCtx::default()
    };
    for RoomSlot { room_type, level, members, .. } in slots {
        if room_type != "CORRIDOR"
            && room_type != "ELEVATOR"
            && (!exclude_private_facility_level || room_type != "PRIVATE")
        {
            ctx.facility_level_sum += *level;
        }
        if room_type == "DORMITORY" && !members.is_empty() {
            ctx.dorm_occupants += members.len() as i64;
            ctx.dorm_level_sum += *level;
        }
    }
    ctx
}

// 2.8.01 与公开招募表一致，通关 0-2 开放前两位，办公室二、三级各开放一位。
pub(crate) const INITIAL_RECRUIT_SLOTS: i64 = 2;
const OFFICE_SLOTS: [(&str, i64); 2] = [("2", 2), ("3", 3)];

fn unlocked_office_slots(state: &mut PlayerState, level: i64) -> i64 {
    // 竣工即生效，不等下次同步招募页。已开放的槽位与公开招募一样保留。
    OFFICE_SLOTS.iter().filter(|&&(id, required)| {
        level >= required
            || matches!(state.get_i64(&["recruit", "normal", "slots", id, "state"]), Some(1..=3))
    }).count() as i64
}

pub(crate) fn extra_recruit_slots(state: &mut PlayerState, slots: &[RoomSlot]) -> i64 {
    let level = slots
        .iter()
        .filter(|slot| slot.room_type == "HIRE")
        .map(|slot| slot.level)
        .max()
        .unwrap_or(0);
    unlocked_office_slots(state, level)
}

pub fn extra_recruit_slots_from_state(state: &mut PlayerState) -> i64 {
    let level = crate::construction::highest_level(state, "HIRE");
    unlocked_office_slots(state, level)
}

/// 「每有 N 名…」的步长：N 既可能是富文本标签，也可能是纯数字（官方中枢技能用纯数字）。
fn step_after_phrase(text: &str, phrase: &str) -> Option<i64> {
    let pos = text.find(phrase)? + phrase.len();
    let rest = text[pos..].trim_start();
    let rest = rest.strip_prefix('有').unwrap_or(rest).trim_start();
    if rest.starts_with("<@cc.") {
        return skill_values(rest, 0).next().and_then(tag_number).map(|number| number.value as i64);
    }
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<i64>().ok()
}

fn faction_term(text: &str) -> Option<&str> {
    crate::room::speed::description_term_id(text)
        .filter(|term| !term.starts_with("cc.nation."))
}

fn control_faction_term(description: &str) -> Option<&str> {
    faction_term(description.split_once("中枢内每有")?.1)
}

fn external_faction_term(description: &str) -> Option<&str> {
    if description.contains("中枢内每有") || description.contains("宿舍和活动室以外") {
        return None;
    }
    faction_term(description.split_once("每有")?.1)
}

fn work_facility_term(description: &str) -> Option<&str> {
    let (head, _) = description.split_once("宿舍和活动室以外")?;
    faction_term(&head[head.rfind("<$cc.")?..])
}

fn term_counts<'a>(
    state: &mut PlayerState,
    package: &Package,
    members: &[i64],
    terms: impl Iterator<Item = &'a str>,
) -> HashMap<String, i64> {
    if members.is_empty() {
        return HashMap::new();
    }
    let terms: BTreeSet<_> = terms.collect();
    if terms.is_empty() {
        return HashMap::new();
    }
    let names: Vec<_> = members
        .iter()
        .filter_map(|inst| {
            let id = state.get_str(&["troop", "chars", &inst.to_string(), "charId"])?;
            super::text::character_name(package, &id)
        })
        .collect();
    terms
        .into_iter()
        .filter_map(|term| {
            let roster = super::text::term_member_names(package, term);
            if roster.is_empty() {
                return None;
            }
            let count = names
                .iter()
                .filter(|&&name| roster.iter().any(|member| member == name))
                .count();
            Some((term.to_owned(), count as i64))
        })
        .collect()
}

fn ctx_from_active(
    state: &mut PlayerState,
    slots: &[RoomSlot],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: Option<&Package>,
) -> ResourcePointCtx {
    let exclude_private = facility_level_scope_enabled(state);
    let mut ctx = ctx_from_slots(state, slots, exclude_private);
    let package = some_or!(package, return ctx);
    let mut control = Vec::new();
    let mut external = Vec::new();
    let mut work = Vec::new();
    for RoomSlot { room_type: room, members: occupants, .. } in slots {
        if matches!(room.as_str(), "PRIVATE" | "CORRIDOR" | "ELEVATOR") {
            continue;
        }
        let roster = if room == "CONTROL" { &mut control } else { &mut external };
        for &inst in occupants.iter().filter(|&&inst| inst > 0) {
            roster.push(inst);
            if room != "DORMITORY" {
                work.push(inst);
            }
        }
    }
    let control_terms = control
        .iter()
        .filter_map(|inst| active.get(inst))
        .flatten()
        .filter_map(|buff| control_faction_term(&buff.description));
    let all_buffs = || active.values().flatten();
    ctx.control_factions = term_counts(state, package, &control, control_terms);
    ctx.external_factions = term_counts(
        state, package, &external,
        all_buffs().filter_map(|buff| external_faction_term(&buff.description)),
    );
    ctx.work_tag_counts = term_counts(
        state, package, &work,
        all_buffs().filter_map(|buff| work_facility_term(&buff.description)),
    );
    ctx
}

#[derive(Debug, Clone, Copy)]
struct TagNumber {
    value: f64,
    has_percent: bool,
    end: usize,
}

fn tag_number(tag: SkillValue<'_>) -> Option<TagNumber> {
    Some(TagNumber {
        value: tag.raw.trim_end_matches('%').parse().ok()?,
        has_percent: tag.raw.ends_with('%'),
        end: tag.end,
    })
}

fn first_number_after(text: &str, from: usize) -> Option<TagNumber> {
    tag_number(stat_values(text, from).next()?)
}

fn first_number_in_any_tag_after(text: &str, from: usize) -> Option<TagNumber> {
    skill_values(text, from).find_map(tag_number)
}

fn number_before(text: &str, at: usize) -> Option<TagNumber> {
    let head = &text[..at];
    skill_values(head, 0).filter_map(tag_number).filter(|number| {
        let gap = head[number.end..]
            .trim_start_matches(['<', '/', '>', ' '])
            .trim_end_matches('<');
        matches!(gap, "" | "点" | "层" | "个" | "处")
    }).last()
}

fn resource_tags(text: &str) -> impl Iterator<Item = &str> {
    cc_terms(text).filter(|term| term.starts_with("bd_"))
}

fn resource_tag_position(text: &str, tag: &str) -> Option<usize> {
    text.find(&format!("<$cc.{tag}>"))
}

fn value_for_tag(text: &str, tag: &str) -> Option<f64> {
    let pos = resource_tag_position(text, tag)?;
    if let Some(after) = first_number_after(text, pos) {
        return Some(after.value);
    }
    number_before(text, pos).map(|before| before.value)
}

pub(crate) fn scaled_bonus<'a>(
    text: &'a str,
    pool: &HashMap<String, i64>,
    step: f64,
    legacy: bool,
) -> Option<(&'a str, f64)> {
    if step <= 0.0 {
        return None;
    }
    let start = text.find("<$cc.bd_")? + "<$cc.".len();
    let (tag, tail) = text[start..].split_once('>')?;
    // 旧速度规则的取值窗口含资源标签末尾的 >，共 40 个字符。
    let rate = if legacy {
        percentages(&tail.chars().take(39).collect::<String>()).next()?
    } else {
        percentages(tail).next()?
    };
    let points = pool.get(tag).copied().unwrap_or_default().max(0) as f64;
    Some((tag, (points / step).floor() * rate))
}

fn consumption_step(rest: &str) -> Option<(f64, &str)> {
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("拥有").or_else(|| rest.strip_prefix('有')).unwrap_or(rest).trim_start();
    let (step, tail) = if rest.starts_with("<@cc.") {
        let number = tag_number(skill_values(rest, 0).next()?)?;
        (number.value, &rest[number.end..])
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        (rest[..digits].parse().ok()?, &rest[digits..])
    };
    let tail = tail.trim_start();
    let tail = tail.strip_prefix("</>").unwrap_or(tail).trim_start();
    let mut tail = tail.strip_prefix(['点', '瓶', '个', '层'])?;
    while tail.starts_with("<@cc.") {
        tail = tail.split_once('>')?.1;
    }
    tail.starts_with("<$cc.bd_").then_some((step, tail))
}

/// 加工站和会客室使用百分点，5.0 表示 +5%。
pub fn resource_point_scaled_percent(
    description: &str,
    pool: &HashMap<String, i64>,
) -> Option<f64> {
    let (step, tail) = consumption_step(description.split_once('每')?.1)?;
    Some(scaled_bonus(tail, pool, step, false)?.1 * 100.0)
}

fn is_consumption_clause(text: &str) -> bool {
    text.match_indices('每').any(|(pos, marker)| consumption_step(&text[pos + marker.len()..]).is_some())
}

fn plain_number_after(text: &str, phrase: &str) -> Option<i64> {
    let pos = text.find(phrase)? + phrase.len();
    let rest = text[pos..].trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<i64>().ok()
}

fn strip_transformation(clause: &str) -> &str {
    let convert = some_or!(clause.find("转化为"), return clause);
    match clause[..convert].rfind("每") {
        Some(cut) => &clause[..cut],
        None => clause,
    }
}

fn active_from_state(
    state: &mut PlayerState,
    package: &Package,
    slots: &[RoomSlot],
) -> HashMap<i64, Vec<ActiveBuff>> {
    let elapsed_clock_active = crate::accrue::building_clock(state).is_some();
    let mut active = HashMap::new();
    for RoomSlot { room_type: room, members, .. } in slots {
        for inst in members {
            let key = inst.to_string();
            let Some(operator) = Operator::read(state, &key) else { continue };
            let dispersed = elapsed_clock_active
                && room != "DORMITORY"
                && read_building_ap(state, &key).unwrap_or(MAX_AP as f64) <= 0.0;
            active.insert(*inst, operator.buffs(package, room, dispersed));
        }
    }
    active
}

pub fn resource_pool_from_state(
    state: &mut PlayerState,
    package: &Package,
) -> RuleResult<HashMap<String, i64>> {
    let slots = RoomSlot::registered(state);
    let active = active_from_state(state, package, &slots);
    resource_pool_from_active(state, &slots, &active, Some(package))
}

/// 客户端以零表示失效的旧产出，未产出过的标签保持缺失。
pub fn write_from_active(
    state: &mut PlayerState,
    slots: &[RoomSlot],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: Option<&Package>,
) -> RuleResult<usize> {
    let mut produced: HashMap<(&str, &str), HashMap<String, i64>> = HashMap::new();
    for_each_producer(state, slots, active, package, |slot, _, points| {
        if !points.is_empty() {
            let totals = produced.entry((&slot.room_type, &slot.slot_id)).or_default();
            for (tag, value) in points {
                *totals.entry(tag).or_insert(0) += value;
            }
        }
    });
    let mut changed = 0usize;
    let empty = HashMap::new();
    for slot in slots {
        let room = slot.room_type.as_str();
        let id = slot.slot_id.as_str();
        if !state.contains(&["building", "rooms", room, id, "buff"]) {
            continue;
        }
        let current = state.object_keys(&["building", "rooms", room, id, "buff", "point"])
            .unwrap_or_default();
        let desired = produced.get(&(room, id)).unwrap_or(&empty);
        for tag in &current {
            let path = ["building", "rooms", room, id, "buff", "point", tag];
            let want = desired.get(tag).copied().unwrap_or(0);
            if state.get_i64_or_zero(&path) != want {
                state.set_i64(&path, want)?;
                changed += 1;
            }
        }
        for (tag, want) in desired {
            if *want <= 0 || current.iter().any(|existing| existing == tag) {
                continue;
            }
            state.set_i64(&["building", "rooms", room, id, "buff", "point", tag], *want)?;
            changed += 1;
        }
    }
    Ok(changed)
}
