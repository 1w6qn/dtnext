mod coefficient;
mod production;
mod recovery;
mod room_products;

use std::collections::{BTreeMap, HashMap, HashSet};

use dtnext_rules_core::prelude::*;

use super::{points_to_scale, room_has_name};
use crate::building_skills::ActiveBuff;
use crate::building_timeline::ActivationFlag;
use crate::skill_text::{character_name, term_member_names};
pub(super) use coefficient::{
    control_coefficient_value, control_target_room, resource_scaled_control_value,
};
pub(super) use recovery::{control_aegir_personal_rate, control_room_mood_penalty};
pub(super) use room_products::{control_room_products, room_product_family};
pub(crate) use room_products::{control_trade_limit, ControlRoomProducts};

/// 控制中枢线格式投影值（心情类已换算为 ×100 的整数；生产系数为小数比例）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControlProjection {
    pub global_ap_cost: i64,
    pub per_inst_ap_cost: Vec<(i64, i64)>,
    pub room_ap_costs: Vec<(&'static str, i64)>,
    pub dorm_recover: i64,
    pub manufacture_speed: f64,
    /// 仅贵金属配方制造站生效的全局生产力（`control_prod_bd_spd`）。
    pub manufacture_gold_speed: f64,
    pub trading_speed: f64,
    pub hire_speed: f64,
    /// 只比较办公室固有联络速度的全局阈值技能。
    pub(crate) hire_threshold_bonus: Option<(f64, f64)>,
    /// 仅作用于计算技能的设施计数，不改变真实房间或电力。
    pub(crate) extra_power_facilities: i64,
    pub(crate) abyssal_manufacture: Option<(f64, f64)>,
    pub(crate) room_products: HashMap<String, ControlRoomProducts>,
    pub meeting_speed_up: f64,
    pub(crate) meeting_special_speed: f64,
    pub training_speed: f64,
}

const CONTROL_MOOD_COST_PREFIX: &str = "control_mp_cost";
pub const CONTROL_EXPANSION: ActivationFlag =
    ActivationFlag(&["building", "controlMoodExpansionSince"]);
pub const CONTROL_FACTION_MOOD: ActivationFlag =
    ActivationFlag(&["building", "controlFactionMoodSince"]);
pub const CONTROL_TRADE_THRESHOLD: ActivationFlag =
    ActivationFlag(&["building", "controlTradeThresholdSince"]);
const CONTROL_TRAINING_SCOPE: &[&str] = &["building", "controlTrainingScopeSince"];
const CONTROL_STATIC_SKILL_SCOPE: &[&str] = &["building", "controlStaticSkillScopeSince"];
pub const CONTROL_FACTION_ROSTER: ActivationFlag =
    ActivationFlag(&["building", "controlFactionRosterSince"]);

activation_switch!(
    CONTROL_TRAINING_SCOPE,
    control_training_scope_enabled,
    enable_control_training_scope
);

pub fn control_static_skill_scope_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_STATIC_SKILL_SCOPE).is_some()
}

pub fn enable_control_static_skill_scope(state: &mut PlayerState, now: i64) -> RuleResult {
    if !control_static_skill_scope_enabled(state) {
        crate::ext::ext_set_i64(state, CONTROL_STATIC_SKILL_SCOPE, now)?;
    }
    crate::building_skills::ACTIVITY_ROOM_EXCLUSION.activate(state, now)?;
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub(super) struct RoomOccupancy {
    pub(super) slots: Vec<(String, Vec<String>)>,
    pub(super) dispersed_control: HashSet<i64>,
    pub(super) training_specialization: bool,
    pub(super) faction_roster: bool,
}

pub(super) fn training_specialization_active(
    state: &mut PlayerState,
    slot: &str,
    members: &[i64],
) -> bool {
    if state.get_i64(&["building", "rooms", "TRAINING", slot, "trainee", "state"]) != Some(1) {
        return false;
    }
    state
        .get_i64(&[
            "building",
            "rooms",
            "TRAINING",
            slot,
            "trainee",
            "charInstId",
        ])
        .filter(|inst| members.contains(inst))
        .is_some_and(|_| {
            state
                .get_i64(&[
                    "building",
                    "rooms",
                    "TRAINING",
                    slot,
                    "trainee",
                    "targetSkill",
                ])
                .is_some_and(|skill| (0..=2).contains(&skill))
        })
}

impl RoomOccupancy {
    pub(super) fn matches_faction(
        &self,
        package: &Package,
        char_id: &str,
        kind: FactionKind,
        term: &str,
    ) -> bool {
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

pub fn parse_percent_values(description: &str) -> Vec<f64> {
    crate::skill_text::percentages(description).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FactionKind {
    Group,
    Tag,
    Nation,
}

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

pub(super) fn char_in_faction(
    package: &Package,
    char_id: &str,
    kind: FactionKind,
    term: &str,
) -> bool {
    let Some(rec) = package.character(char_id) else {
        return false;
    };
    match kind {
        FactionKind::Group => {
            if term.eq_ignore_ascii_case("sp") {
                return rec.bool("IsSpChar") == Some(true);
            }
            rec.str("GroupId")
                .is_some_and(|group| group.eq_ignore_ascii_case(term))
        }
        FactionKind::Tag => rec
            .str("TeamId")
            .is_some_and(|team| team.eq_ignore_ascii_case(term)),
        FactionKind::Nation => rec
            .str("NationId")
            .is_some_and(|nation| nation.eq_ignore_ascii_case(term)),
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

struct ControlSkills<'a> {
    members: &'a [(i64, String)],
    occupancy: &'a RoomOccupancy,
    package: &'a Package,
    pool: &'a HashMap<String, i64>,
    current_scope: bool,
    training_scope: bool,
    activity_room_exclusion: bool,
}

impl ControlSkills<'_> {
    fn has_partner(&self, holder: i64, name: &str, require_working: bool) -> bool {
        self.members.iter().any(|(inst, id)| {
            *inst != holder
                && (!require_working || !self.occupancy.dispersed_control.contains(inst))
                && character_name(self.package, id) == Some(name)
        })
    }

    fn room_has_operator(&self, room_type: &str, name: &str) -> bool {
        self.occupancy
            .slots
            .iter()
            .any(|(room, chars)| room == room_type && room_has_name(self.package, chars, name))
    }
}

#[derive(Default)]
struct GroupMaxima<'a>(BTreeMap<&'a str, f64>);

impl<'a> GroupMaxima<'a> {
    fn record(&mut self, group: &'a str, value: f64) {
        let best = self.0.entry(group).or_insert(f64::MIN);
        if value > *best {
            *best = value;
        }
    }

    fn total(&self) -> f64 {
        self.0
            .values()
            .copied()
            .filter(|value| *value > f64::MIN)
            .sum()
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
    let skills = ControlSkills {
        members,
        occupancy,
        package,
        pool,
        current_scope: elapsed || control_static_skill_scope,
        training_scope: control_training_scope,
        activity_room_exclusion,
    };
    let recovery = skills.recovery(active, expand_control_skills, faction_recovery);
    let production = skills.production(active, local_trade_threshold);

    ControlProjection {
        global_ap_cost: points_to_scale(recovery.global_points),
        per_inst_ap_cost: members
            .iter()
            .map(|(inst, _)| {
                let personal = recovery.faction_bonus.get(inst).copied().unwrap_or(0.0);
                (*inst, points_to_scale(recovery.stacked_points + personal))
            })
            .collect(),
        room_ap_costs: recovery.room_ap_costs,
        dorm_recover: points_to_scale(dorm_global),
        manufacture_speed: production.speed("MANUFACTURE"),
        manufacture_gold_speed: production.speed("MANUFACTURE_GOLD"),
        trading_speed: production.speed("TRADING"),
        hire_speed: production.speed("HIRE"),
        hire_threshold_bonus: production.hire_threshold_bonus,
        extra_power_facilities: production.extra_power_facilities,
        abyssal_manufacture: production.abyssal_manufacture,
        room_products: HashMap::new(),
        meeting_speed_up: production.speed("MEETING"),
        meeting_special_speed: production.speed("MEETING_SPECIAL"),
        training_speed: production.speed("TRAINING"),
    }
}

pub(super) fn write_control_projection(
    state: &mut PlayerState,
    slot_id: &str,
    projection: &ControlProjection,
) -> RuleResult<usize> {
    let mut written = 0;
    let existing = state
        .object_keys(&["building", "rooms", "CONTROL", slot_id, "buff", "apCost"])
        .unwrap_or_default();
    let mut write_cost = |room: &str, field: &str, value: i64| {
        write_i64_count(
            state,
            &["building", "rooms", "CONTROL", slot_id, "buff", room, field],
            value,
        )
    };
    written += write_cost("global", "apCost", projection.global_ap_cost)?;
    for key in existing {
        if key.parse::<i64>().is_ok_and(|id| {
            !projection.per_inst_ap_cost.iter().any(|(inst, _)| *inst == id)
        }) {
            written += write_cost("apCost", &key, 0)?;
        }
    }
    for (inst, value) in &projection.per_inst_ap_cost {
        written += write_cost("apCost", &inst.to_string(), *value)?;
    }
    for (room, value) in &projection.room_ap_costs {
        written += write_cost(room, "apCost", *value)?;
    }
    written += write_cost("dormitory", "recover", projection.dorm_recover)?;
    let speed_fields = [
        (
            "manufacture",
            "speed",
            projection.manufacture_speed + projection.manufacture_gold_speed,
        ),
        ("trading", "speed", projection.trading_speed),
        ("meeting", "speedUp", projection.meeting_speed_up),
        ("meeting", "sSpeed", projection.meeting_special_speed),
        ("training", "speed", projection.training_speed),
    ];
    for (room, field, value) in speed_fields {
        let path = ["building", "rooms", "CONTROL", slot_id, "buff", room, field];
        written += write_f64_count(state, &path, value)?;
    }
    Ok(written)
}

fn write_f64_count(state: &mut PlayerState, path: &[&str], value: f64) -> RuleResult<usize> {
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

pub(super) fn write_i64_count(
    state: &mut PlayerState,
    path: &[&str],
    value: i64,
) -> RuleResult<usize> {
    if state.get_i64(path) == Some(value) {
        return Ok(0);
    }
    state
        .set_i64(path, value)
        .map(|_| 1)
        .map_err(|err| RuleError::internal(err.to_string()))
}
