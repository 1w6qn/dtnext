use std::collections::HashMap;

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::AMIYA;

use super::{MoodRates, Roster};
use crate::building_skills::ActiveBuff;
use crate::mood::control::{
    char_in_faction, control_aegir_personal_rate, control_projection_from_active,
    control_room_mood_penalty, control_room_products, control_static_skill_scope_enabled,
    control_training_scope_enabled, training_specialization_active, write_control_projection,
    ControlProjection, FactionKind, RoomOccupancy, CONTROL_EXPANSION, CONTROL_FACTION_MOOD,
    CONTROL_FACTION_ROSTER, CONTROL_TRADE_THRESHOLD,
};
use crate::mood::{
    keyword_text, parse_mood_cost_points, parse_vup_values, points_to_scale, skill_mood_cost,
    STANDARD_WORK_COST,
};
use crate::skill_text::character_name;

pub(super) struct ControlMood {
    pub(super) enabled: bool,
    pub(super) relief: i64,
    pub(super) projection: Option<ControlProjection>,
    members: Vec<(i64, String)>,
    occupancy: RoomOccupancy,
    has_reset_partner: bool,
    resets_sui: bool,
    double: Option<f64>,
    mujica: i64,
}

impl Roster {
    fn occupancy(&self, state: &mut PlayerState) -> RoomOccupancy {
        let mut occupancy = RoomOccupancy {
            faction_roster: CONTROL_FACTION_ROSTER.enabled(state),
            ..RoomOccupancy::default()
        };
        for info in &self.slots {
            if info.room_type == "CONTROL" {
                occupancy.dispersed_control.extend(
                    info.members.iter().copied().filter(|inst| !self.working.contains(inst)),
                );
            }
            let chars = info
                .members
                .iter()
                .filter_map(|inst| self.char_ids.get(inst).cloned())
                .collect::<Vec<_>>();
            if info.room_type == "TRAINING"
                && training_specialization_active(state, &info.slot_id, &info.members)
            {
                occupancy.training_specialization = true;
            }
            if !chars.is_empty() {
                occupancy.slots.push((info.room_type.clone(), chars));
            }
        }
        occupancy
    }

    pub(super) fn project_control(
        &self,
        state: &mut PlayerState,
        package: &Package,
        building: Option<Record<'_>>,
        dorm_global: f64,
        activity_room_exclusion: bool,
        resources: &HashMap<String, i64>,
    ) -> RuleResult<ControlMood> {
        let occupancy = self.occupancy(state);
        let members: Vec<_> = self
            .slots
            .iter()
            .filter(|info| info.room_type == "CONTROL")
            .flat_map(|info| &info.members)
            .filter_map(|inst| self.char_ids.get(inst).map(|id| (*inst, id.clone())))
            .collect();
        let relief = building
            .and_then(|root| root.table("ControlData"))
            .and_then(|control| control.i64("BasicCostBuff"))
            .or_internal("缺少控制中枢心情消耗加成")?
            .saturating_neg()
            .saturating_mul(
                members
                    .iter()
                    .filter(|(inst, _)| self.working.contains(inst))
                    .count() as i64,
            );
        let control_training_scope = self.elapsed_clock_active && control_training_scope_enabled(state);
        let control_static_skill_scope = control_static_skill_scope_enabled(state);
        let enabled = self.elapsed_clock_active || control_static_skill_scope;
        let local_trade_threshold = CONTROL_TRADE_THRESHOLD.enabled(state);
        let projection =
            if let Some(center) = self.slots.iter().find(|info| info.room_type == "CONTROL") {
                let mut projection = control_projection_from_active(
                    &members,
                    &self.active,
                    package,
                    dorm_global,
                    &occupancy,
                    control_training_scope,
                    activity_room_exclusion,
                    control_static_skill_scope,
                    resources,
                    self.elapsed_clock_active,
                    CONTROL_EXPANSION.enabled(state),
                    CONTROL_FACTION_MOOD.enabled(state),
                    local_trade_threshold,
                );
                if enabled {
                    projection.room_products = control_room_products(
                        &self.slots,
                        &members,
                        &self.active,
                        &self.char_ids,
                        package,
                        local_trade_threshold,
                        control_static_skill_scope && !self.elapsed_clock_active,
                    );
                }
                write_control_projection(state, &center.slot_id, &projection)?;
                Some(projection)
            } else {
                None
            };

        let has_amiya = members.iter().any(|(_, id)| id == AMIYA);
        let has_reset_partner = members.iter().any(|(_, id)| id == "char_4182_oblvns");
        let control_buffs = || members.iter().flat_map(|(holder, _)| self.buffs(*holder));
        let resets_sui =
            control_buffs().any(|buff| buff.buff_id.starts_with("control_facCostReset"));
        let double = control_buffs()
            .filter(|buff| has_amiya && buff.buff_id.starts_with("control_mp_cost_double"))
            .filter_map(|buff| parse_vup_values(&buff.description).first().copied())
            .max_by(f64::total_cmp);
        let mujica = resources
            .get("bd_mujica")
            .copied()
            .unwrap_or_default()
            .max(0);
        Ok(ControlMood {
            enabled,
            relief,
            projection,
            members,
            occupancy,
            has_reset_partner,
            resets_sui,
            double,
            mujica,
        })
    }
}

impl MoodRates<'_> {
    pub(super) fn control_scale(&self, state: &mut PlayerState, inst: i64) -> i64 {
        let control = &self.control;
        let global = control
            .projection
            .as_ref()
            .and_then(|projection| {
                projection
                    .per_inst_ap_cost
                    .iter()
                    .find(|(target, _)| *target == inst)
            })
            .map_or(0, |(_, value)| *value);
        let buffs = self.roster.buffs(inst);
        let owns = |prefix: &str| buffs.iter().any(|buff| buff.buff_id.starts_with(prefix));
        let mut personal = self.control_skill_scale(inst, buffs);
        let id = self.roster.char_ids.get(&inst);
        let name = id.and_then(|id| character_name(self.package, id));
        personal = self.control_partner_scale(inst, name, personal);
        if let Some(rate) = control_aegir_personal_rate(
            state,
            self.package,
            &self.roster.slots,
            &self.roster.char_ids,
            inst,
            &self.roster.active,
        ) {
            personal += points_to_scale(rate);
        }
        if control.resets_sui
            && id.is_some_and(|id| char_in_faction(self.package, id, FactionKind::Group, "sui"))
        {
            personal = personal.max(0);
        }
        if let Some(double) = control.double.filter(|_| {
            id.is_some_and(|id| id == AMIYA) || owns("control_mp_cost_double")
        }) {
            personal += points_to_scale(double);
        }
        if control.has_reset_partner && owns("control_mp_cost_reset") {
            personal = personal.max(0);
        }
        -STANDARD_WORK_COST + control.relief + global + personal
            - control_room_mood_penalty(&control.members, &self.roster.active, inst)
    }

    fn control_skill_scale(&self, inst: i64, buffs: &[ActiveBuff]) -> i64 {
        let control = &self.control;
        let mujica = control.mujica;
        let eligible = buffs.iter().filter(|buff| {
            let id = &buff.buff_id;
            (!id.starts_with("control_mp_cost&bd3") || mujica >= 40)
                && !id.starts_with("control_mp_aegir1")
                && !id.starts_with("control_mp_bd&trade")
                && !id.starts_with("control_clue_cost")
                && !id.starts_with("control_mp&meet_spd")
                && (!id.starts_with("control_meeting&mp_cost")
                    || control.members.iter().any(|(other, id)| {
                        *other != inst && self.roster.working.contains(other)
                            && control.occupancy.matches_faction(
                                self.package,
                                id,
                                FactionKind::Group,
                                "sargon",
                            )
                    }))
        });
        let mut personal = -points_to_scale(skill_mood_cost(eligible));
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
                let rate = parse_mood_cost_points(desc).unwrap_or_default();
                personal -= points_to_scale((mujica as f64 / step).floor() * rate);
            }
        }
        personal
    }

    fn control_partner_scale(&self, inst: i64, name: Option<&str>, mut personal: i64) -> i64 {
        let targets_me = |text: &str| keyword_text(text).is_some_and(|target| Some(target) == name);
        for (other, _) in self
            .control
            .members
            .iter()
            .filter(|(other, _)| *other != inst)
        {
            for buff in self.roster.buffs(*other) {
                let desc = &buff.description;
                if buff.buff_id.starts_with("control_mp&meet_spd") && targets_me(desc) {
                    personal -= points_to_scale(parse_mood_cost_points(desc).unwrap_or_default());
                } else if buff.buff_id.starts_with("control_dorm_rec2") {
                    if let Some((_, clause)) = desc
                        .split_once("；当与")
                        .filter(|(_, text)| targets_me(text))
                    {
                        personal += points_to_scale(
                            parse_vup_values(clause)
                                .first()
                                .copied()
                                .unwrap_or_default(),
                        );
                    }
                }
            }
        }
        personal
    }
}
