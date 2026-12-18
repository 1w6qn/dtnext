//! 控制中枢技能条件、设施加成与中枢投影。

use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, GAME_DATA_TABLE};
use super::*;

pub(super) fn control_aegir_personal_rate(
    state: &mut PlayerState,
    package: &Package,
    rooms: &[(String, Vec<i64>)],
    char_ids: &HashMap<i64, String>,
    inst: i64,
    active: &HashMap<i64, Vec<ActiveBuff>>,
) -> Option<f64> {
    let buffs = active.get(&inst)?;
    let aegir = buffs
        .iter()
        .find(|buff| buff.buff_id.starts_with("control_mp_aegir1"))?;
    let outside_dorm = rooms
        .iter()
        .filter(|(room, _)| room != "DORMITORY" && room != "PRIVATE")
        .flat_map(|(_, members)| members.iter())
        .filter(|other| {
            char_ids
                .get(other)
                .is_some_and(|id| char_in_faction(package, id, FactionKind::Group, "abyssal"))
        })
        .count();
    let values = parse_vup_values(&aegir.description);
    if outside_dorm > 0 {
        let drain = parse_mood_cost_points(&aegir.description)
            .unwrap_or_else(|| values.first().copied().unwrap_or(0.0));
        Some(-drain * outside_dorm as f64)
    } else {
        let dorm_full = rooms
            .iter()
            .filter(|(room, _)| room == "DORMITORY")
            .flat_map(|(_, members)| members.iter())
            .any(|other| {
                char_ids
                    .get(other)
                    .is_some_and(|id| char_in_faction(package, id, FactionKind::Group, "abyssal"))
                    && read_building_ap(state, &other.to_string()).unwrap_or(MAX_AP as f64)
                        >= MAX_AP as f64
            });
        Some(
            values.first().copied().unwrap_or(0.0)
                + if dorm_full {
                    values.get(1).copied().unwrap_or(0.0)
                } else {
                    0.0
                },
        )
    }
}

pub(super) fn control_room_mood_penalty(
    members: &[(i64, String)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    target: i64,
) -> i64 {
    let mut rates: HashMap<&str, f64> = HashMap::new();
    for (holder, _) in members {
        let Some(buffs) = active.get(holder) else {
            continue;
        };
        for buff in buffs {
            let id = buff_group_key(&buff.buff_id);
            let global = id == "control_clue_cost";
            let others = id == "control_clue_cost&faction";
            if !global && !others {
                continue;
            }
            if others && *holder == target {
                continue;
            }
            if global && !buff.description.contains("控制中枢内所有干员") {
                continue;
            }
            if let Some(cost) = parse_mood_cost_points(&buff.description) {
                let rate = rates.entry(id).or_insert(f64::MIN);
                *rate = rate.max(cost);
            }
        }
    }
    points_to_scale(
        rates
            .values()
            .copied()
            .filter(|value| *value > f64::MIN)
            .sum(),
    )
}

/// 控制中枢线格式投影值（心情类已换算为 ×100 的整数；生产系数为小数比例）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControlProjection {
    /// `buff.global.apCost`：中枢内所有干员心情恢复（同种效果取最高）。
    pub global_ap_cost: i64,
    /// `buff.apCost[instId]`：逐干员恢复量（各持有者叠加）。
    pub per_inst_ap_cost: Vec<(i64, i64)>,
    /// `buff.<room>.apCost`：其他/部分设施在岗干员恢复（room2 / room1）。
    pub room_ap_costs: Vec<(&'static str, i64)>,
    /// `buff.dormitory.recover`：宿舍全局恢复。
    pub dorm_recover: i64,
    /// `buff.manufacture.speed`：所有制造站生产力（小数，0.02 = +2%）。
    pub manufacture_speed: f64,
    /// 仅贵金属配方制造站生效的全局生产力（`control_prod_bd_spd`）。
    pub manufacture_gold_speed: f64,
    /// `buff.trading.speed`：所有贸易站订单效率。
    pub trading_speed: f64,
    /// 人力办公室联络速度。
    pub hire_speed: f64,
    /// 只比较办公室固有联络速度的全局阈值技能。
    pub(crate) hire_threshold_bonus: Option<(f64, f64)>,
    /// 仅作用于计算技能的设施计数，不改变真实房间或电力。
    pub(crate) extra_power_facilities: i64,
    /// 集群狩猎的每名制造站深海猎人效率和单站上限。
    pub(crate) abyssal_manufacture: Option<(f64, f64)>,
    pub(crate) room_products: HashMap<String, ControlRoomProducts>,
    /// `buff.meeting.speedUp`：会客室线索搜集速度。
    pub meeting_speed_up: f64,
    /// `buff.training.speed`：训练室专精速度。
    pub training_speed: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct ControlRoomProducts {
    pub speed: f64,
    pub gold_speed: f64,
    pub experience_speed: f64,
    pub order_limit: i64,
}

pub(super) fn room_product_family(buff: &ActiveBuff, local_trade_threshold: bool) -> Option<&'static str> {
    match buff_group_key(&buff.buff_id) {
        "control_mp_psk" | "control_prod_fraction" | "control_bd_spd" => Some("MANUFACTURE"),
        "control_tra_limit&spd" | "control_tra_limit&spd2" => Some("TRADING"),
        "control_tra_limit&spd3" if local_trade_threshold => Some("TRADING"),
        _ => None,
    }
}

fn member_order_limit(description: &str) -> i64 {
    description
        .split_once("订单上限")
        .and_then(|(_, tail)| parse_next_stat_tag(tail))
        .map_or(0, |(_, value)| value as i64)
}

/// 仅逐人累加的中枢技能影响订单数。三人门槛技能只加速。
pub(crate) fn control_trade_limit(buff: &ActiveBuff) -> i64 {
    if room_product_family(buff, false) == Some("TRADING") {
        member_order_limit(&buff.description)
    } else {
        0
    }
}

/// 作用于目标房间内成员的中枢技能；与全局速度加成分开。
pub(super) fn control_room_products(
    slots: &[(String, String, i64, Vec<i64>)],
    control_members: &[(i64, String)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
    package: &Package,
    local_trade_threshold: bool,
    select_highest_per_family: bool,
) -> HashMap<String, ControlRoomProducts> {
    let source: Vec<&ActiveBuff> = if select_highest_per_family {
        let mut selected = BTreeMap::<(i64, String), &ActiveBuff>::new();
        for (inst, _) in control_members {
            for buff in active.get(inst).into_iter().flatten() {
                if room_product_family(buff, local_trade_threshold).is_none() {
                    continue;
                }
                let key = (*inst, buff.family().as_str().to_owned());
                selected
                    .entry(key)
                    .and_modify(|previous| {
                        if (buff.cond_phase, buff.cond_level, buff.buff_id.as_str())
                            > (previous.cond_phase, previous.cond_level, previous.buff_id.as_str())
                        {
                            *previous = buff;
                        }
                    })
                    .or_insert(buff);
            }
        }
        selected.into_values().collect()
    } else {
        control_members
            .iter()
            .filter_map(|(inst, _)| active.get(inst))
            .flatten()
            .collect()
    };
    let modifiers: Vec<_> = source
        .into_iter()
        .filter_map(|buff| {
            let target = room_product_family(buff, local_trade_threshold)?;
            let desc = buff.description.as_str();
            let (kind, term) = parse_faction_term(desc)?;
            Some((target, faction_matcher(package, kind, term), buff))
        })
        .collect();
    if modifiers.is_empty() {
        return HashMap::new();
    }
    let mut result = HashMap::new();
    for (slot, room, _, members) in slots {
        let mut products = ControlRoomProducts::default();
        for (target, matches, buff) in &modifiers {
            if room != target {
                continue;
            }
            let count = members
                .iter()
                .filter_map(|inst| char_ids.get(inst))
                .filter(|id| matches(id))
                .count();
            if count == 0 {
                continue;
            }
            let desc = &buff.description;
            let percents = parse_percent_values(desc);
            let Some(speed) = percents.first() else {
                continue;
            };
            if buff_group_key(&buff.buff_id) == "control_tra_limit&spd3" {
                let need = parse_vup_values(desc).first().copied().unwrap_or(0.0);
                if need > 0.0 && count as f64 >= need {
                    products.speed += speed;
                }
                continue;
            }
            if buff.buff_id.starts_with("control_mp_psk") {
                products.experience_speed += speed * count as f64;
                products.gold_speed += percents.get(1).copied().unwrap_or(0.0) * count as f64;
            } else {
                products.speed += speed * count as f64;
            }
            products.order_limit = products
                .order_limit
                .saturating_add(member_order_limit(desc).saturating_mul(count as i64));
        }
        if products != ControlRoomProducts::default() {
            result.insert(slot.clone(), products);
        }
    }
    result
}

/// 其他设施（room2）心情恢复作用域，官方键名与存档一致。
const OTHER_FACILITY_ROOMS: [&str; 5] = ["power", "manufacture", "trading", "hire", "meeting"];
/// 部分设施（room1）：发电/人力/会客。
const PARTIAL_FACILITY_ROOMS: [&str; 3] = ["power", "hire", "meeting"];
/// 「魔王」关键词对应的干员（阿米娅本体与近卫形态）。
const MOWANG_CHARS: [&str; 2] = ["char_002_amiya", "char_1001_amiya2"];
/// 控制中枢心情类 buff 前缀（`_double`/`_reset` 另有特判，不在此族）。
const CONTROL_MOOD_COST_PREFIX: &str = "control_mp_cost";
const CONTROL_EXPANSION: &[&str] = &["building", "controlMoodExpansionSince"];
const CONTROL_FACTION_MOOD: &[&str] = &["building", "controlFactionMoodSince"];
const CONTROL_TRADE_THRESHOLD: &[&str] = &["building", "controlTradeThresholdSince"];
const CONTROL_TRAINING_SCOPE: &[&str] = &["building", "controlTrainingScopeSince"];
const CONTROL_STATIC_SKILL_SCOPE: &[&str] = &["building", "controlStaticSkillScopeSince"];
const CONTROL_FACTION_ROSTER: &[&str] = &["building", "controlFactionRosterSince"];

pub fn control_faction_roster_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_FACTION_ROSTER).is_some()
}

pub fn enable_control_faction_roster(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, CONTROL_FACTION_ROSTER, now)?;
    Ok(())
}

pub fn control_expansion_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_EXPANSION).is_some()
}

pub fn enable_control_expansion(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, CONTROL_EXPANSION, now)?;
    Ok(())
}

pub fn control_faction_mood_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_FACTION_MOOD).is_some()
}

pub fn enable_control_faction_mood(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, CONTROL_FACTION_MOOD, now)?;
    Ok(())
}

pub fn control_trade_threshold_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_TRADE_THRESHOLD).is_some()
}

pub fn enable_control_trade_threshold(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, CONTROL_TRADE_THRESHOLD, now)?;
    Ok(())
}
pub fn control_training_scope_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_TRAINING_SCOPE).is_some()
}

pub fn enable_control_training_scope(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !control_training_scope_enabled(state) {
        crate::ext::ext_set_i64(state, CONTROL_TRAINING_SCOPE, now)?;
    }
    Ok(())
}

pub fn control_static_skill_scope_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_STATIC_SKILL_SCOPE).is_some()
}

pub fn enable_control_static_skill_scope(
    state: &mut PlayerState,
    now: i64,
) -> Result<(), RuleError> {
    if !control_static_skill_scope_enabled(state) {
        crate::ext::ext_set_i64(state, CONTROL_STATIC_SKILL_SCOPE, now)?;
    }
    crate::building_skills::enable_activity_room_exclusion(state, now)?;
    Ok(())
}


/// 控制中枢全局生产系数：buffId 前缀 → 目标房间（与参考实现 `CONTROL_TARGET_PREFIX` 同口径）。
pub(super) fn control_target_room(buff_id: &str) -> Option<&'static str> {
    const TABLE: &[(&str, &'static str)] = &[
        ("control_prod_", "MANUFACTURE"),
        ("control_token_prod_", "MANUFACTURE"),
        ("control_bd_spd", "MANUFACTURE"),
        ("control_tra_", "TRADING"),
        ("control_token_tra_", "TRADING"),
        ("control_dorm_", "DORMITORY"),
        ("control_upMeeting", "MEETING"),
        ("control_meeting", "MEETING"),
        ("control_train_spd", "TRAINING"),
        ("control_hire_", "HIRE"),
        ("control_mp_bd&trade", "TRADING"),
        ("control_mp&meet_spd", "MEETING"),
    ];
    TABLE
        .iter()
        .find(|(prefix, _)| buff_id.starts_with(prefix))
        .map(|(_, room)| *room)
}

/// 中文房间名 → 房间类型（条件技能描述里的「进驻在<X>的干员」）。
fn room_name_to_type(text: &str) -> Option<&'static str> {
    const TABLE: &[(&str, &'static str)] = &[
        ("制造站", "MANUFACTURE"),
        ("贸易站", "TRADING"),
        ("会客室", "MEETING"),
        ("发电站", "POWER"),
        ("宿舍", "DORMITORY"),
        ("办公室", "HIRE"),
        ("训练室", "TRAINING"),
        ("加工站", "WORKSHOP"),
        ("控制中枢", "CONTROL"),
    ];
    TABLE
        .iter()
        .find(|(name, _)| text.contains(name))
        .map(|(_, room)| *room)
}

/// 基建在岗干员分布（控制中枢全局系数的条件技能计数用）。
#[derive(Debug, Clone, Default)]
pub(super) struct RoomOccupancy {
    /// 每个房间槽位：(房间类型, 在岗干员 charId)。
    pub(super) slots: Vec<(String, Vec<String>)>,
    pub(super) training_specialization: bool,
    pub(super) faction_roster: bool,
}
pub(super) fn training_specialization_active(state: &mut PlayerState, slot: &str, members: &[i64]) -> bool {
    if state.get_i64(&["building", "rooms", "TRAINING", slot, "trainee", "state"]) != Some(1) {
        return false;
    }
    state
        .get_i64(&["building", "rooms", "TRAINING", slot, "trainee", "charInstId"])
        .filter(|inst| members.contains(inst))
        .is_some_and(|_| {
            state
                .get_i64(&["building", "rooms", "TRAINING", slot, "trainee", "targetSkill"])
                .is_some_and(|skill| (0..=2).contains(&skill))
        })
}


impl RoomOccupancy {
    pub(super) fn matches_faction(&self, package: &Package, char_id: &str, kind: FactionKind, term: &str) -> bool {
        // “异格”按档案标记，其他技能名单有定义时不扩大到整国或整队。
        if self.faction_roster && !(kind == FactionKind::Group && term.eq_ignore_ascii_case("sp")) {
            faction_matcher(package, kind, term)(char_id)
        } else {
            char_in_faction(package, char_id, kind, term)
        }
    }

    fn members(&self) -> impl Iterator<Item = &str> + '_ {
        self.slots
            .iter()
            .flat_map(|(_, chars)| chars.iter().map(|char_id| char_id.as_str()))
    }

    /// 基建内在岗干员里属于该派系的人数。
    fn members_matching(&self, package: &Package, kind: FactionKind, term: &str) -> usize {
        self.members()
            .filter(|char_id| self.matches_faction(package, char_id, kind, term))
            .count()
    }

    fn members_matching_except_room(
        &self,
        package: &Package,
        kind: FactionKind,
        term: &str,
        excluded_room: &str,
    ) -> usize {
        self.slots
            .iter()
            .filter(|(room, _)| room != excluded_room)
            .flat_map(|(_, chars)| chars)
            .filter(|char_id| self.matches_faction(package, char_id, kind, term))
            .count()
    }

    /// 指定房间类型内属于该派系的人数（各槽位合计）。
    fn room_members_matching(
        &self,
        room: &str,
        package: &Package,
        kind: FactionKind,
        term: &str,
    ) -> usize {
        self.slots
            .iter()
            .filter(|(room_type, _)| room_type == room)
            .map(|(_, chars)| {
                chars
                    .iter()
                    .filter(|char_id| self.matches_faction(package, char_id, kind, term))
                    .count()
            })
            .sum()
    }

    /// 指定房间类型里「该派系人数 ≥ need」的槽位数（「每个存在 N 名…的贸易站」）。
    fn rooms_with_at_least(
        &self,
        room: &str,
        package: &Package,
        kind: FactionKind,
        term: &str,
        need: usize,
    ) -> usize {
        self.slots
            .iter()
            .filter(|(room_type, _)| room_type == room)
            .filter(|(_, chars)| {
                chars
                    .iter()
                    .filter(|char_id| self.matches_faction(package, char_id, kind, term))
                    .count()
                    >= need
            })
            .count()
    }
}

/// 描述里所有带 `%` 的数值（`<@cc.vup>+2%</>` → 0.02、`<@cc.vdown>-15%</>` → -0.15）。
pub fn parse_percent_values(description: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut rest = description;
    loop {
        let up = rest.find("<@cc.vup>").map(|pos| (pos, "<@cc.vup>".len()));
        let down = rest
            .find("<@cc.vdown>")
            .map(|pos| (pos, "<@cc.vdown>".len()));
        let (start, tag_len) = match (up, down) {
            (None, None) => break,
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (Some(a), Some(b)) => {
                if a.0 <= b.0 {
                    a
                } else {
                    b
                }
            }
        };
        let after = &rest[start + tag_len..];
        let Some(end) = after.find('<') else { break };
        let raw = after[..end].trim();
        if let Some(number) = raw.strip_suffix('%') {
            if let Ok(value) = number.trim().parse::<f64>() {
                out.push(value / 100.0);
            }
        }
        rest = &after[end..];
    }
    out
}

/// 资源点消费型控制系数：`每有 N 点 <$cc.bd_x> … +M%`。
///
/// 返回 `(资源标签, floor(池/步长) × M)`；标签保留 `bd_` 前缀，与 resource_points 的池键一致。
pub(super) fn resource_scaled_control_value(
    description: &str,
    pool: &HashMap<String, i64>,
) -> Option<(String, f64)> {
    let every = description.find("每有")?;
    let step = parse_vup_values(&description[every..]).first().copied()?;
    if step <= 0.0 {
        return None;
    }
    let tag_start = description.find("<$cc.bd_")? + "<$cc.".len();
    let rest = &description[tag_start..];
    let tag_end = rest.find('>')?;
    let tag = rest[..tag_end].to_string();
    let percent = parse_percent_values(&rest[tag_end + 1..])
        .into_iter()
        .next()?;
    let points = pool.get(&tag).copied().unwrap_or(0).max(0) as f64;
    Some((tag, (points / step).floor() * percent))
}

/// 中枢生产加成返回目标房间和小数比例，无法识别的条件按零处理。
pub(super) fn control_coefficient_value(
    buff: &ActiveBuff,
    self_inst: i64,
    members: &[(i64, String)],
    occupancy: &RoomOccupancy,
    package: &Package,
    pool: &HashMap<String, i64>,
    elapsed: bool,
    control_training_scope: bool,
    activity_room_exclusion: bool,
    control_static_skill_scope: bool,
) -> Option<(&'static str, f64)> {
    let target = control_target_room(&buff.buff_id)?;
    let description = buff.description.as_str();
    let percentages = parse_percent_values(description);
    let current_control_scope = elapsed || control_static_skill_scope;
    if buff.buff_id.starts_with("control_train_spd") && control_training_scope {
        let value = if occupancy.training_specialization {
            percentages.first().copied()?
        } else {
            0.0
        };
        return Some((target, value));
    }
    if current_control_scope && buff.buff_id.starts_with("control_meeting&ord") {
        let name = keyword_text(description.split_once("时，当")?.1)?;
        let present = occupancy
            .slots
            .iter()
            .filter(|(room, _)| room == "MEETING")
            .any(|(_, chars)| room_has_name(package, chars, name));
        return Some((target, if present { *percentages.first()? } else { 0.0 }));
    }
    if current_control_scope && buff.buff_id.starts_with("control_meeting&mp_cost") {
        let term = description
            .split_once('；')
            .map(|(first, _)| first)
            .unwrap_or(description);
        let (kind, faction) = parse_faction_term(term)?;
        let count = if activity_room_exclusion {
            occupancy.members_matching_except_room(package, kind, faction, "PRIVATE")
        } else {
            occupancy.members_matching(package, kind, faction)
        } as f64;
        let rate = *percentages.first()?;
        return Some((
            target,
            (count * rate).min(*percentages.get(1).unwrap_or(&f64::INFINITY)),
        ));
    }
    if current_control_scope && buff.buff_id.starts_with("control_mp&meet_spd") {
        let partner = keyword_text(description)?;
        let matched = members
            .iter()
            .filter(|(inst, _)| *inst != self_inst)
            .any(|(_, id)| character_name(package, id) == Some(partner));
        return Some((target, if matched { *percentages.first()? } else { 0.0 }));
    }
    if buff.buff_id.starts_with("control_prod_bd_spd") {
        let every = description.find("每有")?;
        let base = parse_percent_values(&description[..every])
            .first()
            .copied()
            .unwrap_or(0.0);
        let (_, scaled) = resource_scaled_control_value(description, pool)?;
        return Some(("MANUFACTURE_GOLD", base + scaled));
    }
    if buff.buff_id.starts_with("control_mp_bd&trade") {
        let (_, scaled) = resource_scaled_control_value(description, pool)?;
        return Some((target, scaled));
    }
    if buff.buff_id.starts_with("control_prod_tra_spd") {
        let trading = percentages.first().copied().unwrap_or(0.0);
        let manufacture = percentages.get(1).copied().unwrap_or(0.0);
        let external = pool.get("bd_wang_1").copied().unwrap_or(0);
        let field = pool.get("bd_wang_2").copied().unwrap_or(0);
        return Some(if external >= field {
            ("TRADING", trading)
        } else {
            ("MANUFACTURE", manufacture)
        });
    }
    let base = percentages.first().copied()?;
    // token 类：「当与 X 干员进驻控制中枢一起工作时」。
    if description.contains("当与") && description.contains("一起工作") {
        let (kind, term) = parse_faction_term(description)?;
        // 「一起工作」指的是另一名干员（持有者自身属该派系时不算）。
        let matched = members.iter().any(|(inst, char_id)| {
            *inst != self_inst && occupancy.matches_faction(package, char_id, kind, term)
        });
        return Some((target, if matched { base } else { 0.0 }));
    }
    // 数量门槛类：「如果有 2 台以上<tag>进驻在发电站」。
    if description.contains("台以上") {
        let met = if current_control_scope {
            let (prefix, _) = description.split_once("台以上")?;
            let need = keyword_text(prefix)?.parse::<usize>().ok()?;
            let count = occupancy
                .slots
                .iter()
                .filter(|(room, _)| room == "POWER")
                .flat_map(|(_, ids)| ids)
                .filter(|id| matches_described_faction(package, id, description))
                .count();
            count >= need
        } else {
            let need = parse_vup_values(description)
                .first()
                .copied()
                .unwrap_or(0.0);
            let (kind, term) = parse_faction_term(description)?;
            occupancy.room_members_matching("POWER", package, kind, term) as f64 >= need
        };
        return Some((target, if met { base } else { 0.0 }));
    }
    // 房间计数类：「每个存在 3 名<派系>干员的贸易站」。
    if description.contains("每个存在") {
        let need = parse_vup_values(description)
            .first()
            .copied()
            .unwrap_or(0.0);
        let (kind, term) = parse_faction_term(description)?;
        let room = room_name_to_type(description).unwrap_or(target);
        let rooms = occupancy.rooms_with_at_least(room, package, kind, term, need as usize);
        return Some((target, base * rooms as f64));
    }
    // 房间派系计数类：「每个进驻在制造站的<派系>干员」。
    if description.contains("每个进驻在") {
        let (kind, term) = parse_faction_term(description)?;
        let room = room_name_to_type(description).unwrap_or(target);
        let count = occupancy.room_members_matching(room, package, kind, term);
        return Some((target, base * count as f64));
    }
    // 全基建派系计数类：「基建内（不包含副手…）每有 1 名<派系>干员」，可带上限。
    if description.contains("每有")
        && description.contains("干员")
        && !description.contains("热情值")
    {
        let (kind, term) = parse_faction_term(description)?;
        let count = occupancy.members_matching(package, kind, term);
        let mut value = base * count as f64;
        if let Some(cap) = percentages.get(1).copied() {
            value = value.min(cap);
        }
        return Some((target, value));
    }
    // 不把未识别条件中的百分比当作固定加成。
    if description.contains("当") || description.contains("若") || description.contains("小于")
    {
        return Some((target, 0.0));
    }
    Some((target, base))
}

/// 派系/阵营关键词种类（官方富文本 `<$cc.g.X>` / `<$cc.tag.X>` / `<$cc.nation.X>`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FactionKind {
    Group,
    Tag,
    Nation,
}

/// 从描述里解析派系关键词（如 `<$cc.g.sp>` → ("sp")）。
pub(super) fn parse_faction_term(description: &str) -> Option<(FactionKind, &str)> {
    let candidates = [
        ("<$cc.g.", FactionKind::Group),
        ("<$cc.tag.", FactionKind::Tag),
        ("<$cc.nation.", FactionKind::Nation),
    ];
    let mut best: Option<(usize, FactionKind, &str)> = None;
    for (prefix, kind) in candidates {
        let Some(start) = description.find(prefix) else {
            continue;
        };
        let rest = &description[start + prefix.len()..];
        let Some(end) = rest.find('>') else { continue };
        if best.map(|(pos, _, _)| start < pos).unwrap_or(true) {
            best = Some((start, kind, &rest[..end]));
        }
    }
    best.map(|(_, kind, term)| (kind, term))
}

/// 干员是否属于派系关键词（sp=异格，g=GroupId，tag=TeamId，nation=NationId）。
pub(super) fn char_in_faction(package: &Package, char_id: &str, kind: FactionKind, term: &str) -> bool {
    let Some(rec) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
        return false;
    };
    match kind {
        FactionKind::Group => {
            if term.eq_ignore_ascii_case("sp") {
                return rec.bool("IsSpChar").unwrap_or(false);
            }
            rec.str("GroupId")
                .map(|group| group.eq_ignore_ascii_case(term))
                .unwrap_or(false)
        }
        FactionKind::Tag => rec
            .str("TeamId")
            .map(|team| team.eq_ignore_ascii_case(term))
            .unwrap_or(false),
        FactionKind::Nation => rec
            .str("NationId")
            .map(|nation| nation.eq_ignore_ascii_case(term))
            .unwrap_or(false),
    }
}

pub fn matches_described_faction(package: &Package, char_id: &str, desc: &str) -> bool {
    parse_faction_term(desc)
        .is_some_and(|(kind, term)| faction_matcher(package, kind, term)(char_id))
}

fn faction_matcher<'a>(
    package: &'a Package,
    kind: FactionKind,
    term: &'a str,
) -> impl Fn(&str) -> bool + 'a {
    let namespace = match kind {
        FactionKind::Group => "g",
        FactionKind::Nation => "nation",
        FactionKind::Tag => "tag",
    };
    let names = term_member_names(package, &format!("cc.{namespace}.{term}"));
    move |char_id| {
        if names.is_empty() {
            char_in_faction(package, char_id, kind, term)
        } else {
            character_name(package, char_id)
                .is_some_and(|name| names.iter().any(|candidate| candidate == name))
        }
    }
}

/// 官服三名 &faction[900] 持有者的 global.apCost 取最大值 25，逐人 apCost 取总和 75。
/// 贵金属生产加成单列，避免作用于作战记录和基建材料。
pub(super) fn control_projection_from_active(
    members: &[(i64, String)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: &Package,
    dorm_global: f64,
    occupancy: &RoomOccupancy,
    control_training_scope: bool,
    activity_room_exclusion: bool,
    control_static_skill_scope: bool,
    pool: &HashMap<String, i64>,
    elapsed: bool,
    expand_control_skills: bool,
    faction_recovery: bool,
    local_trade_threshold: bool,
) -> ControlProjection {
    let current_control_scope = elapsed || control_static_skill_scope;
    let has_mowang = members
        .iter()
        .any(|(_, char_id)| MOWANG_CHARS.contains(&char_id.as_str()));
    let mut holder_totals: Vec<f64> = Vec::new();
    let mut faction_bonus: HashMap<i64, f64> = HashMap::new();
    let mut other_facility = 0.0_f64;
    let mut partial_facility = 0.0_f64;
    let mut lonely = false;
    let mut expanded = 0.0_f64;
    let expandable = if expand_control_skills {
        term_member_names(package, "cc.c.skill")
    } else {
        Vec::new()
    };
    for (inst, _char_id) in members {
        let Some(buffs) = active.get(inst) else {
            continue;
        };
        let mut best: HashMap<String, f64> = HashMap::new();
        let mut expandable_best: HashMap<&str, f64> = HashMap::new();
        for buff in buffs {
            let id = buff.buff_id.as_str();
            let desc = buff.description.as_str();
            let values = parse_vup_values(desc);
            let Some(base) = values.first().copied() else {
                continue;
            };
            let global_recovery = id.starts_with(CONTROL_MOOD_COST_PREFIX)
                || (current_control_scope
                    && (id.starts_with("control_mp_aegir2")
                        || id.starts_with("control_allCost_condChar")));
            if global_recovery
                && !id.starts_with("control_mp_cost_double")
                && !id.starts_with("control_mp_cost_reset")
            {
                if !desc.contains("控制中枢内") || desc.contains("每有") {
                    continue;
                }
                if id.starts_with("control_allCost_condChar") {
                    let partner = desc
                        .split_once("当与")
                        .and_then(|(_, tail)| tail.split_once("<@cc.kw>"))
                        .and_then(|(_, tail)| tail.split_once("</>"))
                        .map(|(name, _)| name);
                    let Some(partner) = partner else { continue };
                    let paired = members.iter().any(|(other_inst, other_id)| {
                        other_inst != inst
                            && character_name(package, other_id) == Some(partner)
                    });
                    if !paired {
                        continue;
                    }
                }
                let mut value = base;
                if faction_recovery && buff_group_key(id) == "control_mp_cost&faction2" {
                    let eligible: Vec<_> = members
                        .iter()
                        .filter(|(_, char_id)| matches_described_faction(package, char_id, desc))
                        .map(|(inst, _)| *inst)
                        .collect();
                    let count = eligible.len() as f64;
                    // 2.7.91 文案的 0.2 实为同派系追加量；全员量经 PRTS《吽》r446454 校注为 0.05。
                    value = 0.05 * count;
                    for member in eligible {
                        *faction_bonus.entry(member).or_default() += base * count;
                    }
                } else if desc.contains("每个") {
                    if let Some((kind, term)) = parse_faction_term(desc) {
                        let count = members
                            .iter()
                            .filter(|(_, other)| occupancy.matches_faction(package, other, kind, term))
                            .count();
                        value = base * count as f64;
                    }
                }
                let group = buff_group_key(id).to_string();
                if !expandable.is_empty()
                    && package
                        .record(BUILDING_TABLE, BUFFS_CONTAINER, id)
                        .and_then(|row| row.str("BuffName"))
                        .is_some_and(|name| expandable.iter().any(|eligible| eligible == name))
                {
                    let entry = expandable_best.entry(buff_group_key(id)).or_default();
                    *entry = entry.max(value);
                }
                let entry = best.entry(group).or_insert(f64::MIN);
                if value > *entry {
                    *entry = value;
                }
                continue;
            }
            if desc.contains("其他设施") {
                let mut value = base;
                if current_control_scope && id.starts_with("control_mp_bd_cost_expand") {
                    if let Some([step, extra, ..]) = desc
                        .split_once("每有")
                        .map(|(_, clause)| parse_vup_values(clause))
                        .as_deref()
                    {
                        if *step > 0.0 {
                            value += (pool.get("bd_b1").copied().unwrap_or(0).max(0) as f64 / step)
                                .floor()
                                * extra;
                        }
                    }
                }
                if desc.contains("魔王") && has_mowang {
                    if let Some(extra) = values.get(1).copied() {
                        value += extra;
                    }
                }
                other_facility = other_facility.max(value);
            } else if desc.contains("部分设施") {
                partial_facility = partial_facility.max(base);
                lonely |= expand_control_skills && buff_group_key(id) == "control_mp_lonely";
            }
        }
        expanded += expandable_best.values().sum::<f64>();
        let total: f64 = best.values().copied().filter(|v| *v > f64::MIN).sum();
        holder_totals.push(total);
    }
    let global_points = holder_totals
        .iter()
        .copied()
        .fold(0.0_f64, |acc, value| acc.max(value));
    let stacked_points: f64 = holder_totals.iter().sum();
    let mut room_ap_costs = Vec::with_capacity(OTHER_FACILITY_ROOMS.len());
    for room in OTHER_FACILITY_ROOMS {
        let partial = if PARTIAL_FACILITY_ROOMS.contains(&room) { partial_facility } else { 0.0 };
        let points = other_facility.max(partial + if lonely { expanded } else { 0.0 });
        room_ap_costs.push((room, points_to_scale(points)));
    }
    // 生产系数（control_prod/tra/meeting/hire/train）：同种效果取最高后跨技能求和。
    let mut prod_best: HashMap<&'static str, HashMap<String, f64>> = HashMap::new();
    let mut hire_threshold_bonus: Option<(f64, f64)> = None;
    let mut extra_power_facilities = 0_i64;
    let mut abyssal_manufacture: Option<(f64, f64)> = None;
    for (inst, _char_id) in members {
        let Some(buffs) = active.get(inst) else {
            continue;
        };
        for buff in buffs {
            if buff.buff_id.starts_with(CONTROL_MOOD_COST_PREFIX) {
                continue;
            }
            if current_control_scope && room_product_family(buff, local_trade_threshold).is_some() {
                continue;
            }
            let desc = buff.description.as_str();
            if current_control_scope && buff.buff_id.starts_with("control_mp_aegir2") {
                if let Some(term) = desc
                    .split_once("<$cc.c.abyssal2_")
                    .and_then(|(_, tail)| tail.split_once('>'))
                    .map(|(code, _)| format!("cc.c.abyssal2_{code}"))
                    .and_then(|term| package.record(GAME_DATA_TABLE, "TermDescriptionDict", &term))
                    .and_then(|record| record.str("Description"))
                {
                    if let [per, cap, ..] = parse_percent_values(term).as_slice() {
                        if abyssal_manufacture.is_none_or(|(previous, _)| *per > previous) {
                            abyssal_manufacture = Some((*per, *cap));
                        }
                    }
                }
                continue;
            }
            if current_control_scope && buff_group_key(&buff.buff_id) == "control_hire_spd" {
                if let [threshold, bonus, ..] = parse_percent_values(desc).as_slice() {
                    if hire_threshold_bonus.is_none_or(|(_, previous)| *bonus > previous) {
                        hire_threshold_bonus = Some((*threshold, *bonus));
                    }
                }
                continue;
            }
            if current_control_scope && buff.buff_id.starts_with("control_pow_bot") {
                if let Some(name) = keyword_text(desc) {
                    if occupancy.slots.iter().any(|(room, chars)| {
                        room == "POWER" && room_has_name(package, chars, name)
                    }) {
                        if let Some(count) = parse_vup_values(desc).first() {
                            extra_power_facilities = extra_power_facilities.max(*count as i64);
                        }
                    }
                }
                continue;
            }
            let Some((target, value)) = control_coefficient_value(
                buff,
                *inst,
                members,
                occupancy,
                package,
                pool,
                elapsed,
                control_training_scope,
                activity_room_exclusion,
                control_static_skill_scope,
            )
            else {
                continue;
            };
            let group = buff_group_key(&buff.buff_id).to_string();
            let entry = prod_best
                .entry(target)
                .or_default()
                .entry(group)
                .or_insert(f64::MIN);
            if value > *entry {
                *entry = value;
            }
        }
    }
    let mut prod_totals: HashMap<&'static str, f64> = HashMap::new();
    for (target, groups) in prod_best {
        let total: f64 = groups
            .values()
            .copied()
            .filter(|value| *value > f64::MIN)
            .sum();
        prod_totals.insert(target, total);
    }
    ControlProjection {
        global_ap_cost: points_to_scale(global_points),
        per_inst_ap_cost: members
            .iter()
            .map(|(inst, _)| {
                let personal = faction_bonus.get(inst).copied().unwrap_or(0.0);
                (*inst, points_to_scale(stacked_points + personal))
            })
            .collect(),
        room_ap_costs,
        dorm_recover: points_to_scale(dorm_global),
        manufacture_speed: prod_totals.get("MANUFACTURE").copied().unwrap_or(0.0),
        manufacture_gold_speed: prod_totals.get("MANUFACTURE_GOLD").copied().unwrap_or(0.0),
        trading_speed: prod_totals.get("TRADING").copied().unwrap_or(0.0),
        hire_speed: prod_totals.get("HIRE").copied().unwrap_or(0.0),
        hire_threshold_bonus,
        extra_power_facilities,
        abyssal_manufacture,
        room_products: HashMap::new(),
        meeting_speed_up: prod_totals.get("MEETING").copied().unwrap_or(0.0),
        training_speed: prod_totals.get("TRAINING").copied().unwrap_or(0.0),
    }
}

/// 客户端未见 hire.spUp、sSpeed 和 roomSpeed 的用法，暂不写入这些中枢子字段。
pub(super) fn write_control_projection(
    state: &mut PlayerState,
    slot_id: &str,
    projection: &ControlProjection,
) -> Result<usize, RuleError> {
    let slot_key = slot_id.to_string();
    let base = ["building", "rooms", "CONTROL", slot_key.as_str(), "buff"];
    let mut written = 0_usize;
    let global_path: Vec<&str> = base.iter().copied().chain(["global", "apCost"]).collect();
    written += write_i64_count(state, &global_path, projection.global_ap_cost)?;
    for (inst, value) in &projection.per_inst_ap_cost {
        let inst_key = inst.to_string();
        let path: Vec<&str> = base
            .iter()
            .copied()
            .chain(["apCost", inst_key.as_str()])
            .collect();
        written += write_i64_count(state, &path, *value)?;
    }
    for (room, value) in &projection.room_ap_costs {
        let path: Vec<&str> = base.iter().copied().chain([*room, "apCost"]).collect();
        written += write_i64_count(state, &path, *value)?;
    }
    let dorm_path: Vec<&str> = base
        .iter()
        .copied()
        .chain(["dormitory", "recover"])
        .collect();
    written += write_i64_count(state, &dorm_path, projection.dorm_recover)?;
    let speed_fields: [(&str, &str, f64); 4] = [
        (
            "manufacture",
            "speed",
            projection.manufacture_speed + projection.manufacture_gold_speed,
        ),
        ("trading", "speed", projection.trading_speed),
        ("meeting", "speedUp", projection.meeting_speed_up),
        ("training", "speed", projection.training_speed),
    ];
    for (room, field, value) in speed_fields {
        let path: Vec<&str> = base.iter().copied().chain([room, field]).collect();
        written += write_f64_count(state, &path, value)?;
    }
    Ok(written)
}

/// 写 f64 字段（值不同才算变更，1e-9 内视为同值），返回是否写入。
fn write_f64_count(state: &mut PlayerState, path: &[&str], value: f64) -> Result<usize, RuleError> {
    if let Some(current) = state.get(path).and_then(|stored| stored.as_f64()) {
        if (current - value).abs() < 1e-9 {
            return Ok(0);
        }
    }
    state
        .set_value(path, serde_json::Value::from(value))
        .map(|_| 1)
        .map_err(|err| RuleError::internal(err.to_string()))
}

/// 写 i64 字段（值不同才算变更），返回是否写入。
pub(super) fn write_i64_count(state: &mut PlayerState, path: &[&str], value: i64) -> Result<usize, RuleError> {
    if state.get_i64(path) == Some(value) {
        return Ok(0);
    }
    state
        .set_i64(path, value)
        .map(|_| 1)
        .map_err(|err| RuleError::internal(err.to_string()))
}

/// 只更新中枢投影，保留 changeScale。
pub fn recompute_control_projection(
    state: &mut PlayerState,
    package: &Package,
) -> Result<ControlProjection, RuleError> {
    let Some(slot_keys) = state.object_keys(&["building", "roomSlots"]) else {
        return Ok(ControlProjection::default());
    };
    let mut control_slot: Option<(String, Vec<i64>)> = None;
    let mut occupancy = RoomOccupancy {
        faction_roster: control_faction_roster_enabled(state),
        ..RoomOccupancy::default()
    };
    let mut room_slots: Vec<(String, String, i64, Vec<i64>)> = Vec::new();
    for slot_id in slot_keys {
        let (room_type, level, members) = room_staffing(state, &slot_id);
        let mut chars = Vec::with_capacity(members.len());
        for inst in members.iter().copied() {
            let key = inst.to_string();
            if let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) {
                chars.push(char_id);
            }
        }
        if room_type == "CONTROL" && control_slot.is_none() {
            control_slot = Some((slot_id.clone(), members.clone()));
        }
        if room_type == "TRAINING"
            && training_specialization_active(state, &slot_id, &members)
        {
            occupancy.training_specialization = true;
        }
        room_slots.push((slot_id, room_type.clone(), level, members));
        occupancy.slots.push((room_type, chars));
    }
    let Some((slot_id, members)) = control_slot else {
        return Ok(ControlProjection::default());
    };
    let mut facts: Vec<(i64, String)> = Vec::new();
    let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
    let mut dorm_best: HashMap<String, f64> = HashMap::new();
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    for inst in members {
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
        let buffs = active_buffs_with_slot_selection(
            package,
            &char_id,
            level,
            phase,
            "CONTROL",
            ap <= 0.0,
            highest_per_slot,
        );
        for buff in &buffs {
            if let Some(points) = parse_control_dorm_points(&buff.description) {
                let group = buff_group_key(&buff.buff_id).to_string();
                let entry = dorm_best.entry(group).or_insert(f64::MIN);
                if points > *entry {
                    *entry = points;
                }
            }
        }
        active.insert(inst, buffs);
        facts.push((inst, char_id));
    }
    let dorm_global: f64 = dorm_best.values().copied().filter(|v| *v > f64::MIN).sum();
    let resource_pool = crate::resource_points::resource_pool_from_active(
        state,
        &room_slots,
        &active,
        Some(package),
    )?;
    let control_training_scope = highest_per_slot && control_training_scope_enabled(state);
    let activity_room_exclusion =
        crate::building_skills::activity_room_exclusion_enabled(state);
    let control_static_skill_scope = control_static_skill_scope_enabled(state);
    let projection = control_projection_from_active(
        &facts,
        &active,
        package,
        dorm_global,
        &occupancy,
        control_training_scope,
        activity_room_exclusion,
        control_static_skill_scope,
        &resource_pool,
        highest_per_slot,
        control_expansion_enabled(state),
        control_faction_mood_enabled(state),
        control_trade_threshold_enabled(state),
    );
    write_control_projection(state, slot_id.as_str(), &projection)?;
    Ok(projection)
}
