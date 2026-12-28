use std::collections::{BTreeMap, HashMap};

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{AMIYA, AMIYA_GUARD};

use super::{
    char_in_faction, matches_described_faction, parse_faction_term, ControlSkills, FactionKind,
    GroupMaxima, CONTROL_MOOD_COST_PREFIX,
};
use crate::building_skills::{buff_group_key, ActiveBuff};
use crate::mood::{
    keyword_text, parse_mood_cost_points, parse_vup_values, points_to_scale, read_building_ap,
    BUFFS_CONTAINER, BUILDING_TABLE, MAX_AP,
};
use crate::room::RoomSlot;
use crate::skill_text::term_member_names;

const OTHER_FACILITY_ROOMS: [&str; 5] = ["power", "manufacture", "trading", "hire", "meeting"];
const PARTIAL_FACILITY_ROOMS: [&str; 3] = ["power", "hire", "meeting"];
/// 「魔王」关键词对应的干员（阿米娅本体与近卫形态）。
const MOWANG_CHARS: [&str; 2] = [AMIYA, AMIYA_GUARD];

pub(in super::super) fn control_aegir_personal_rate(
    state: &mut PlayerState,
    package: &Package,
    rooms: &[RoomSlot],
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
        .filter(|info| !matches!(info.room_type.as_str(), "DORMITORY" | "PRIVATE"))
        .flat_map(|info| info.members.iter())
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
            .filter(|info| info.room_type == "DORMITORY")
            .flat_map(|info| info.members.iter())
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

pub(in super::super) fn control_room_mood_penalty(
    members: &[(i64, String)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    target: i64,
) -> i64 {
    let mut rates: BTreeMap<&str, f64> = BTreeMap::new();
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

pub(super) struct Recovery {
    pub(super) global_points: f64,
    pub(super) stacked_points: f64,
    pub(super) faction_bonus: HashMap<i64, f64>,
    pub(super) room_ap_costs: Vec<(&'static str, i64)>,
}

#[derive(Default)]
struct FacilityRecovery {
    other: f64,
    partial: f64,
    lonely: bool,
    expanded: f64,
}

impl FacilityRecovery {
    fn room_costs(&self) -> Vec<(&'static str, i64)> {
        let mut costs = Vec::with_capacity(OTHER_FACILITY_ROOMS.len());
        for room in OTHER_FACILITY_ROOMS {
            let partial = if PARTIAL_FACILITY_ROOMS.contains(&room) {
                self.partial
            } else {
                0.0
            };
            let points = self
                .other
                .max(partial + if self.lonely { self.expanded } else { 0.0 });
            costs.push((room, points_to_scale(points)));
        }
        costs
    }
}

impl ControlSkills<'_> {
    pub(super) fn recovery(
        &self,
        active: &HashMap<i64, Vec<ActiveBuff>>,
        expand_control_skills: bool,
        faction_recovery: bool,
    ) -> Recovery {
        let has_mowang = self
            .members
            .iter()
            .any(|(_, id)| MOWANG_CHARS.contains(&id.as_str()));
        let mut holder_totals = Vec::new();
        let mut faction_bonus = HashMap::new();
        let mut facilities = FacilityRecovery::default();
        let expandable = if expand_control_skills {
            term_member_names(self.package, "cc.c.skill")
        } else {
            Vec::new()
        };

        for (holder, _) in self.members {
            let Some(buffs) = active.get(holder) else {
                continue;
            };
            let mut best = GroupMaxima::default();
            let mut expandable_best = BTreeMap::<&str, f64>::new();
            for buff in buffs {
                let id = buff.buff_id.as_str();
                let desc = buff.description.as_str();
                let values = parse_vup_values(desc);
                let Some(&base) = values.first() else {
                    continue;
                };
                if self.is_global_recovery(id) {
                    let Some(value) = self.global_recovery_points(
                        *holder,
                        buff,
                        base,
                        faction_recovery,
                        &mut faction_bonus,
                    ) else {
                        continue;
                    };
                    let group = buff_group_key(id);
                    if self.is_expandable(id, &expandable) {
                        let entry = expandable_best.entry(group).or_default();
                        *entry = entry.max(value);
                    }
                    best.record(group, value);
                } else if desc.contains("其他设施") {
                    let value =
                        self.other_facility_points(buff, base, values.get(1).copied(), has_mowang);
                    facilities.other = facilities.other.max(value);
                } else if desc.contains("部分设施") {
                    facilities.partial = facilities.partial.max(base);
                    facilities.lonely |=
                        expand_control_skills && buff_group_key(id) == "control_mp_lonely";
                }
            }
            facilities.expanded += expandable_best.values().sum::<f64>();
            holder_totals.push(best.total());
        }
        let global_points = holder_totals
            .iter()
            .copied()
            .fold(0.0_f64, |acc, value| acc.max(value));
        let stacked_points = holder_totals.iter().sum();
        Recovery {
            global_points,
            stacked_points,
            faction_bonus,
            room_ap_costs: facilities.room_costs(),
        }
    }

    fn is_global_recovery(&self, id: &str) -> bool {
        let global = id.starts_with(CONTROL_MOOD_COST_PREFIX)
            || (self.current_scope
                && (id.starts_with("control_mp_aegir2")
                    || id.starts_with("control_allCost_condChar")));
        global
            && !id.starts_with("control_mp_cost_double")
            && !id.starts_with("control_mp_cost_reset")
    }

    fn global_recovery_points(
        &self,
        holder: i64,
        buff: &ActiveBuff,
        base: f64,
        faction_recovery: bool,
        faction_bonus: &mut HashMap<i64, f64>,
    ) -> Option<f64> {
        let id = buff.buff_id.as_str();
        let desc = buff.description.as_str();
        if !desc.contains("控制中枢内") || desc.contains("每有") {
            return None;
        }
        if id.starts_with("control_allCost_condChar") {
            let partner = keyword_text(desc.split_once("当与")?.1)?;
            if !self.has_partner(holder, partner) {
                return None;
            }
        }
        if faction_recovery && buff_group_key(id) == "control_mp_cost&faction2" {
            let eligible: Vec<_> = self
                .members
                .iter()
                .filter(|(_, char_id)| matches_described_faction(self.package, char_id, desc))
                .map(|(inst, _)| *inst)
                .collect();
            let count = eligible.len() as f64;
            // 2.7.91 文案的 0.2 实为同派系追加量；全员量经 PRTS《吽》r446454 校注为 0.05。
            let value = 0.05 * count;
            for member in eligible {
                *faction_bonus.entry(member).or_default() += base * count;
            }
            return Some(value);
        }
        if desc.contains("每个") {
            if let Some((kind, term)) = parse_faction_term(desc) {
                let count = self
                    .members
                    .iter()
                    .filter(|(_, other)| {
                        self.occupancy
                            .matches_faction(self.package, other, kind, term)
                    })
                    .count();
                return Some(base * count as f64);
            }
        }
        Some(base)
    }

    fn is_expandable(&self, id: &str, expandable: &[String]) -> bool {
        !expandable.is_empty()
            && self
                .package
                .record(BUILDING_TABLE, BUFFS_CONTAINER, id)
                .and_then(|row| row.str("BuffName"))
                .is_some_and(|name| expandable.iter().any(|eligible| eligible == name))
    }

    fn other_facility_points(
        &self,
        buff: &ActiveBuff,
        base: f64,
        extra: Option<f64>,
        has_mowang: bool,
    ) -> f64 {
        let desc = buff.description.as_str();
        let mut value = base;
        if self.current_scope && buff.buff_id.starts_with("control_mp_bd_cost_expand") {
            if let Some([step, extra, ..]) = desc
                .split_once("每有")
                .map(|(_, clause)| parse_vup_values(clause))
                .as_deref()
            {
                if *step > 0.0 {
                    value += (self.pool.get("bd_b1").copied().unwrap_or(0).max(0) as f64 / step)
                        .floor()
                        * extra;
                }
            }
        }
        if desc.contains("魔王") && has_mowang {
            if let Some(extra) = extra {
                value += extra;
            }
        }
        value
    }
}
