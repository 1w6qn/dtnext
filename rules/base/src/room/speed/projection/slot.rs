use std::collections::HashMap;

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::BUILDING_TABLE;

use super::Projection;
use crate::mood::{read_building_ap, MAX_AP};
use crate::room::speed::training::TrainingLevels;
use crate::room::speed::{
    multi_resource_speed_enabled, named_member_count, round4, training_assistant, training_target,
    FacilityCounts, RoomEfficiency, RoomMemberContext, RoomSpeed, TrainingTarget,
};

struct RoomStaff<'a> {
    members: &'a [i64],
    elapsed_training: bool,
    reset_production: bool,
    assistant: Option<i64>,
    chars: Vec<String>,
    mood: HashMap<i64, f64>,
    working_chars: Vec<String>,
}

impl RoomStaff<'_> {
    fn speed_members(&self) -> &[i64] {
        // 训练位不提供基础加成，启用基建时钟后只计算非涣散的协助位。
        if self.elapsed_training {
            self.assistant.as_slice()
        } else {
            self.members
        }
    }

    fn basic_speed(&self, basic: f64, per_member: bool, requires_working: bool) -> f64 {
        let speed_members = self.speed_members();
        if speed_members.is_empty() || (requires_working && self.working_chars.is_empty()) {
            0.0
        } else if per_member && self.reset_production {
            basic * self.working_chars.len() as f64
        } else if per_member {
            basic * speed_members.len() as f64
        } else {
            basic
        }
    }
}

impl Projection<'_> {
    fn staff(
        &self,
        state: &mut PlayerState,
        room: &str,
        slot: &str,
    ) -> Option<(RoomStaff<'_>, Option<TrainingTarget>)> {
        let info = self
            .slots
            .iter()
            .find(|info| info.slot_id == slot && info.room_type == room);
        let members = info.map(|info| info.members.as_slice()).unwrap_or(&[]);
        let elapsed_training = self.elapsed && room == "TRAINING";
        let reset_production = matches!(room, "MANUFACTURE" | "TRADING" | "POWER")
            && crate::trading::PRODUCTION_IDLE.enabled(state);
        let reset_hire = self.hire_tired_work && room == "HIRE";
        if members.is_empty() && !elapsed_training && !reset_production && !reset_hire {
            return None;
        }

        let assistant = if elapsed_training {
            info?;
            training_assistant(state, slot, members).filter(|inst| {
                self.active.contains_key(inst)
                    && read_building_ap(state, &inst.to_string()).unwrap_or(1.0) > 0.0
            })
        } else {
            None
        };
        let training_target = if assistant.is_some() {
            training_target(state, self.package, slot, members)
        } else {
            None
        };

        let chars = members
            .iter()
            .filter_map(|inst| self.char_ids.get(inst).cloned())
            .collect();
        let mood = members
            .iter()
            .map(|inst| {
                let ap = state
                    .get_f64(&["building", "chars", &inst.to_string(), "ap"])
                    .unwrap_or(MAX_AP as f64);
                (*inst, ap)
            })
            .collect();
        let working_chars = members
            .iter()
            .filter(|inst| read_building_ap(state, &inst.to_string()).unwrap_or(1.0) > 0.0)
            .filter_map(|inst| self.char_ids.get(inst).cloned())
            .collect();
        let staff = RoomStaff {
            members,
            elapsed_training,
            reset_production,
            assistant,
            chars,
            mood,
            working_chars,
        };
        Some((staff, training_target))
    }

    pub(super) fn room_speed(
        &self,
        state: &mut PlayerState,
        room: &str,
        slot: &str,
        families: &[&str],
        basic: f64,
        per_member: bool,
    ) -> Option<(RoomSpeed, Option<TrainingLevels>)> {
        let (staff, training_target) = self.staff(state, room, slot)?;
        let training_levels = staff.elapsed_training.then(|| {
            let buffs = staff.assistant.and_then(|inst| self.active.get(&inst));
            TrainingLevels::project(training_target.as_ref(), buffs.map(Vec::as_slice).unwrap_or_default())
        });
        let formula = if room == "MANUFACTURE" {
            state
                .get_str(&["building", "rooms", room, slot, "formulaId"])
                .and_then(|id| self.package.record(BUILDING_TABLE, "ManufactFormulas", &id))
        } else {
            None
        };
        let formula_type = formula.as_ref().and_then(|row| row.str("BuffType"));
        let (trade_order_limit, trade_stock, trade_stock_limit) = trade_limits(state, room, slot);
        let labor_capacity = state.get_i64_or_zero(&["building", "status", "labor", "maxValue"]);
        let warmup_secs = staff
            .members
            .iter()
            .map(|inst| {
                let key = inst.to_string();
                (
                    *inst,
                    state.get_i64_or_zero(&["building", "chars", &key, "warmupSec"]),
                )
            })
            .collect();

        let context = self.member_context(
            state,
            &staff,
            training_target,
            formula_type,
            labor_capacity,
        );
        let central_bonus = self.central_bonus(room, slot, context.formula_type);
        let (power_bonus, abyssal_bonus) = self.manufacture_bonuses(room, &staff.chars);
        let requires_working =
            (self.elapsed && room == "POWER") || (self.hire_tired_work && room == "HIRE");
        let base = staff.basic_speed(basic, per_member, requires_working);
        let efficiency = RoomEfficiency {
            members: staff.speed_members(),
            families,
            pool: self.pool,
            dorm_levels: self.dorm_levels,
            room_gold: self.gold.lines_for_slot(slot),
            facility: FacilityCounts {
                power: self.power_rooms,
                trading: self.trading_rooms,
                members: staff.members.len() as i64,
            },
            extra_recruit_slots: self.extra_recruit_slots,
            trade_order_limit,
            trade_stock,
            trade_stock_limit,
            warmup_secs: &warmup_secs,
            context: &context,
        };
        let mut outcome = efficiency.evaluate(base, central_bonus + power_bonus, abyssal_bonus)?;
        if room == "HIRE" {
            if let Some((threshold, bonus)) = self.control.and_then(|p| p.hire_threshold_bonus) {
                if round4(outcome.speed - central_bonus) < threshold {
                    outcome.speed = round4(outcome.speed + bonus);
                }
            }
        }
        Some((outcome, training_levels))
    }

    fn member_context<'a>(
        &'a self,
        state: &mut PlayerState,
        staff: &'a RoomStaff<'a>,
        training_target: Option<TrainingTarget>,
        formula_type: Option<&'a str>,
        labor_capacity: i64,
    ) -> RoomMemberContext<'a> {
        RoomMemberContext {
            room_chars: &staff.chars,
            mood_by_member: &staff.mood,
            working_room_chars: &staff.working_chars,
            stationed: self.char_ids,
            slots: self.slots,
            package: self.package,
            elapsed: self.elapsed,
            activity_room_exclusion: crate::skills::ACTIVITY_ROOM_EXCLUSION.enabled(state),
            multi_resource_speed: multi_resource_speed_enabled(state),
            manufacture_trade_gold_scope: self.manufacture_trade_gold_scope,
            manufacture_formula_speed_scope: self.manufacture_formula_speed_scope,
            trade_partner_presence: self.trade_partner_presence,
            manufacture_partner_presence: self.manufacture_partner_presence,
            meeting_level_sum: self.meeting_level_sum,
            training_room_level: self.training_room_level,
            formula_type_count: self.formula_type_count,
            formula_type,
            labor_capacity,
            room_members: staff.members,
            active: self.active,
            training_target,
            training_helpers: &self.training_helpers,
        }
    }

    fn central_bonus(&self, room: &str, slot: &str, formula_type: Option<&str>) -> f64 {
        let local = self
            .control
            .and_then(|projection| projection.room_products.get(slot))
            .copied()
            .unwrap_or_default();
        self.control
            .map(|projection| match room {
                "MANUFACTURE" => {
                    projection.manufacture_speed
                        + if formula_type == Some("M_GOLD") {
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
            + match formula_type {
                Some("M_EXP") => local.experience_speed,
                Some("M_GOLD") => local.gold_speed,
                _ => 0.0,
            }
    }

    fn manufacture_bonuses(&self, room: &str, chars: &[String]) -> (f64, f64) {
        if room != "MANUFACTURE" {
            return (0.0, 0.0);
        }
        let power = self
            .power_links
            .manufacture_speed
            .iter()
            .filter(|(name, _)| named_member_count(chars, self.package, &[*name]).unwrap_or(0) > 0)
            .map(|(_, bonus)| *bonus)
            .sum();
        let abyssal = self
            .abyssal
            .as_ref()
            .and_then(|bonus| {
                let count = named_member_count(chars, self.package, &bonus.names)?;
                Some((bonus.per_member * count as f64).min(bonus.cap))
            })
            .unwrap_or(0.0);
        (power, abyssal)
    }
}

fn trade_limits(state: &mut PlayerState, room: &str, slot: &str) -> (i64, i64, i64) {
    if room != "TRADING" {
        return (0, 0, 1);
    }
    let order_limit =
        state.get_i64_or_zero(&["building", "rooms", "TRADING", slot, "buff", "limit"]);
    let stock = state
        .array_len(&["building", "rooms", "TRADING", slot, "stock"])
        .unwrap_or(0) as i64;
    let stock_limit = state
        .get_i64(&["building", "rooms", "TRADING", slot, "stockLimit"])
        .unwrap_or(1)
        .max(1);
    (order_limit, stock, stock_limit)
}
