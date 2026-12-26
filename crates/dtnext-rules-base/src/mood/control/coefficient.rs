use std::collections::HashMap;

use dtnext_rules_core::prelude::*;

use super::{
    matches_described_faction, parse_faction_term, parse_percent_values, ControlSkills,
    RoomOccupancy,
};
use crate::building_skills::ActiveBuff;
use crate::mood::{keyword_text, parse_vup_values};

pub(in super::super) fn control_target_room(buff_id: &str) -> Option<&'static str> {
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

/// 资源标签保留 bd_ 前缀，与资源池键一致。
pub(in super::super) fn resource_scaled_control_value(
    description: &str,
    pool: &HashMap<String, i64>,
) -> Option<(String, f64)> {
    let every = description.find("每有")?;
    let step = parse_vup_values(&description[every..]).first().copied()?;
    let (tag, value) = crate::resource_points::scaled_bonus(description, pool, step, false)?;
    Some((tag.to_string(), value))
}

pub(in super::super) fn control_coefficient_value(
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
    ControlSkills {
        members,
        occupancy,
        package,
        pool,
        current_scope: elapsed || control_static_skill_scope,
        training_scope: control_training_scope,
        activity_room_exclusion,
    }
    .coefficient(buff, self_inst)
}

impl ControlSkills<'_> {
    pub(super) fn coefficient(
        &self,
        buff: &ActiveBuff,
        holder: i64,
    ) -> Option<(&'static str, f64)> {
        let id = buff.buff_id.as_str();
        let target = control_target_room(id)?;
        let desc = buff.description.as_str();
        let percentages = parse_percent_values(desc);

        let value = if id.starts_with("control_train_spd") && self.training_scope {
            conditional_rate(self.occupancy.training_specialization, &percentages)?
        } else if self.current_scope && id.starts_with("control_meeting&ord") {
            let name = keyword_text(desc.split_once("时，当")?.1)?;
            conditional_rate(self.room_has_operator("MEETING", name), &percentages)?
        } else if self.current_scope && id.starts_with("control_meeting&mp_cost") {
            self.meeting_faction_rate(desc, &percentages)?
        } else if self.current_scope && id.starts_with("control_mp&meet_spd") {
            let partner = keyword_text(desc)?;
            conditional_rate(self.has_partner(holder, partner), &percentages)?
        } else if id.starts_with("control_prod_bd_spd") {
            let every = desc.find("每有")?;
            let base = parse_percent_values(&desc[..every])
                .first()
                .copied()
                .unwrap_or(0.0);
            let (_, scaled) = resource_scaled_control_value(desc, self.pool)?;
            return Some(("MANUFACTURE_GOLD", base + scaled));
        } else if id.starts_with("control_mp_bd&trade") {
            let (_, scaled) = resource_scaled_control_value(desc, self.pool)?;
            scaled
        } else if id.starts_with("control_prod_tra_spd") {
            return Some(self.trade_or_manufacture_rate(&percentages));
        } else {
            self.occupancy_rate(holder, target, desc, &percentages)?
        };
        Some((target, value))
    }

    fn meeting_faction_rate(&self, desc: &str, percentages: &[f64]) -> Option<f64> {
        let term = desc.split_once('；').map_or(desc, |(first, _)| first);
        let (kind, faction) = parse_faction_term(term)?;
        let count = if self.activity_room_exclusion {
            self.occupancy
                .members_matching_except_room(self.package, kind, faction, "PRIVATE")
        } else {
            self.occupancy.members_matching(self.package, kind, faction)
        } as f64;
        let rate = *percentages.first()?;
        Some((count * rate).min(*percentages.get(1).unwrap_or(&f64::INFINITY)))
    }

    fn trade_or_manufacture_rate(&self, percentages: &[f64]) -> (&'static str, f64) {
        let trading = percentages.first().copied().unwrap_or(0.0);
        let manufacture = percentages.get(1).copied().unwrap_or(0.0);
        let external = self.pool.get("bd_wang_1").copied().unwrap_or(0);
        let field = self.pool.get("bd_wang_2").copied().unwrap_or(0);
        if external >= field {
            ("TRADING", trading)
        } else {
            ("MANUFACTURE", manufacture)
        }
    }

    fn occupancy_rate(
        &self,
        holder: i64,
        target: &'static str,
        desc: &str,
        percentages: &[f64],
    ) -> Option<f64> {
        let base = percentages.first().copied()?;
        if desc.contains("当与") && desc.contains("一起工作") {
            let (kind, term) = parse_faction_term(desc)?;
            let matched = self.members.iter().any(|(inst, char_id)| {
                *inst != holder
                    && self
                        .occupancy
                        .matches_faction(self.package, char_id, kind, term)
            });
            return Some(if matched { base } else { 0.0 });
        }
        if let Some((prefix, _)) = desc.split_once("台以上") {
            return Some(if self.power_threshold_met(desc, prefix)? {
                base
            } else {
                0.0
            });
        }
        if desc.contains("每个存在") {
            let need = parse_vup_values(desc).first().copied().unwrap_or(0.0);
            let (kind, term) = parse_faction_term(desc)?;
            let room = room_name_to_type(desc).unwrap_or(target);
            let rooms =
                self.occupancy
                    .rooms_with_at_least(room, self.package, kind, term, need as usize);
            return Some(base * rooms as f64);
        }
        if desc.contains("每个进驻在") {
            let (kind, term) = parse_faction_term(desc)?;
            let room = room_name_to_type(desc).unwrap_or(target);
            let count = self
                .occupancy
                .room_members_matching(room, self.package, kind, term);
            return Some(base * count as f64);
        }
        if desc.contains("每有") && desc.contains("干员") && !desc.contains("热情值") {
            let (kind, term) = parse_faction_term(desc)?;
            let count = self.occupancy.members_matching(self.package, kind, term);
            let mut value = base * count as f64;
            if let Some(cap) = percentages.get(1).copied() {
                value = value.min(cap);
            }
            return Some(value);
        }
        // 不把未识别条件中的百分比当作固定加成。
        if desc.contains("当") || desc.contains("若") || desc.contains("小于") {
            return Some(0.0);
        }
        Some(base)
    }

    fn power_threshold_met(&self, desc: &str, prefix: &str) -> Option<bool> {
        if self.current_scope {
            let need = keyword_text(prefix)?.parse::<usize>().ok()?;
            let count = self
                .occupancy
                .slots
                .iter()
                .filter(|(room, _)| room == "POWER")
                .flat_map(|(_, ids)| ids)
                .filter(|id| matches_described_faction(self.package, id, desc))
                .count();
            Some(count >= need)
        } else {
            let need = parse_vup_values(desc).first().copied().unwrap_or(0.0);
            let (kind, term) = parse_faction_term(desc)?;
            Some(
                self.occupancy
                    .room_members_matching("POWER", self.package, kind, term)
                    as f64
                    >= need,
            )
        }
    }
}

fn conditional_rate(matched: bool, percentages: &[f64]) -> Option<f64> {
    if matched {
        percentages.first().copied()
    } else {
        Some(0.0)
    }
}
