use std::collections::HashMap;

use dtnext_rules_core::prelude::*;

use super::{MoodRates, Roster};
use crate::building_skills::{buff_group_key, ActiveBuff};
use crate::mood::room_cost::allows_long_order_cost;
use crate::mood::{
    headcount_relief, keyword_text, matches_described_faction, parse_mood_cost_points,
    parse_mood_eliminate, parse_next_stat_tag, parse_room_wide_relief_points, points_to_scale,
    skill_mood_cost, STANDARD_WORK_COST, WORK_BASE_SCALE,
};
use crate::skill_text::character_name;

#[derive(Default)]
pub(super) struct WorkRoom {
    relief: f64,
    eliminate: bool,
    self_cost_eliminate: bool,
    long_order_cost: bool,
    pub(super) production_idle: bool,
    workers: usize,
}

impl Roster {
    pub(super) fn work_rooms(&self) -> Vec<WorkRoom> {
        self.slots
            .iter()
            .map(|info| {
                let mut room = WorkRoom {
                    workers: info
                        .members
                        .iter()
                        .filter(|id| self.working.contains(*id))
                        .count(),
                    ..WorkRoom::default()
                };
                for buff in info.members.iter().flat_map(|inst| self.buffs(*inst)) {
                    if self.self_cost_elimination_fix
                        && info.room_type == "MANUFACTURE"
                        && buff.buff_id.starts_with("manu_cost_all")
                    {
                        room.self_cost_eliminate = true;
                    } else if parse_mood_eliminate(&buff.description) {
                        room.eliminate = true;
                    }
                    if let Some(points) = parse_room_wide_relief_points(&buff.description) {
                        room.relief = room.relief.max(points);
                    }
                }
                room
            })
            .collect()
    }

    pub(super) fn apply_trade_relief(
        &self,
        rooms: &mut [WorkRoom],
        resources: &HashMap<String, i64>,
    ) {
        let points = resources.get("bd_b1").copied().unwrap_or(0).max(0) as f64;
        for (info, room) in self.slots.iter().zip(rooms) {
            if info.room_type != "TRADING" {
                continue;
            }
            for buff in info.members.iter().flat_map(|inst| self.buffs(*inst)) {
                if let Some(relief) = trade_relief(buff, points) {
                    room.relief = room.relief.max(relief);
                }
            }
        }
    }
}

fn trade_relief(buff: &ActiveBuff, points: f64) -> Option<f64> {
    let desc = &buff.description;
    let relief = match buff_group_key(&buff.buff_id) {
        "trade_cost" => -parse_mood_cost_points(desc).unwrap_or(0.0),
        "trade_cost&bd2" => {
            let (base, extra) = desc.split_once("每有")?;
            let (_, step) = parse_next_stat_tag(extra).filter(|(_, step)| *step > 0.0)?;
            let (_, rate) = extra
                .split_once("额外")
                .and_then(|(_, tail)| parse_next_stat_tag(tail))?;
            -parse_next_stat_tag(base).map_or(0.0, |(_, value)| value)
                - (points / step).floor() * rate
        }
        _ => return None,
    };
    Some(if relief.is_finite() { relief } else { 0.0 })
}

impl MoodRates<'_> {
    pub(super) fn read_order_costs(&mut self, state: &mut PlayerState, scoped: bool) {
        for (info, room) in self.roster.slots.iter().zip(&mut self.rooms) {
            room.long_order_cost =
                allows_long_order_cost(state, &info.slot_id, &info.room_type, scoped);
        }
    }

    pub(super) fn read_production_idle(&mut self, state: &mut PlayerState) -> RuleResult {
        // PRTS《罗德岛基建》：停止工作的设施不再消耗基础心情。
        if crate::trading::PRODUCTION_IDLE.enabled(state) {
            for (info, room) in self.roster.slots.iter().zip(&mut self.rooms) {
                room.production_idle = match info.room_type.as_str() {
                    "MANUFACTURE" => {
                        crate::manufacture::idle(state, self.package, &info.slot_id, self.now)?
                    }
                    "TRADING" => crate::trading::idle(state, &info.slot_id),
                    _ => false,
                };
            }
        }
        Ok(())
    }

    pub(super) fn work_scale(&self, state: &mut PlayerState, index: usize, inst: i64) -> i64 {
        let cost = &self.rooms[index];
        if cost.eliminate {
            return 0;
        }
        let info = &self.roster.slots[index];
        let room = info.room_type.as_str();
        let mut scale = if self.roster.highest_per_slot {
            -STANDARD_WORK_COST + self.control.relief
        } else {
            WORK_BASE_SCALE
        };
        if matches!(room, "MANUFACTURE" | "TRADING") {
            scale += if self.roster.highest_per_slot {
                self.production_relief(room, cost.workers)
            } else {
                headcount_relief(info.members.len())
            };
        }
        scale += points_to_scale(cost.relief);
        let buffs = self.roster.buffs(inst);
        if !self.roster.highest_per_slot {
            return scale - points_to_scale(skill_mood_cost(buffs));
        }
        if let Some(projection) = &self.control.projection {
            let control_room = match room {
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
                .map_or(0, |(_, value)| *value);
        }
        let formula = if room == "MANUFACTURE" {
            state
                .get_str(&["building", "rooms", room, &info.slot_id, "formulaId"])
                .and_then(|id| crate::room_speed::formula_buff_type(self.package, &id))
        } else {
            None
        };
        let eligible = buffs
            .iter()
            .filter(|buff| self.work_skill_applies(index, inst, buff, formula.as_deref()));
        scale -= points_to_scale(skill_mood_cost(eligible));
        if room == "HIRE" {
            let office_relief = buffs
                .iter()
                .filter(|buff| {
                    buff.buff_id.starts_with("hire_spd_cost&clue")
                        && buff.description.contains("每个招募位")
                })
                .filter_map(|buff| parse_mood_cost_points(&buff.description))
                .min_by(f64::total_cmp)
                .unwrap_or_default();
            scale -= points_to_scale(office_relief * self.extra_recruit_slots as f64);
        }
        scale
    }

    fn production_relief(&self, room: &str, workers: usize) -> i64 {
        let field = if room == "MANUFACTURE" {
            "ManufactManpowerCostByNum"
        } else {
            "TradingManpowerCostByNum"
        };
        self.building
            .and_then(|root| root.list(field))
            .and_then(|list| list.i64(workers.min(list.len().saturating_sub(1))))
            .map(i64::saturating_neg)
            .unwrap_or_else(|| headcount_relief(workers))
    }

    fn work_skill_applies(
        &self,
        index: usize,
        inst: i64,
        buff: &ActiveBuff,
        formula: Option<&str>,
    ) -> bool {
        let info = &self.roster.slots[index];
        let room = info.room_type.as_str();
        let cost = &self.rooms[index];
        let workers = cost.workers;
        // 会客室要求同事处于工作状态，贸易站搭档只需进驻。
        let partners = || {
            info.members
                .iter()
                .filter(|other| {
                    **other != inst && (room != "MEETING" || self.roster.working.contains(*other))
                })
                .filter_map(|other| self.roster.char_ids.get(other))
        };
        let family = buff.family().as_str();
        let desc = &buff.description;
        if family == "hire_spd_cost&clue" && desc.contains("每个招募位") {
            return false;
        }
        if room == "MEETING"
            && ((desc.contains("只有自身处于工作状态") && workers != 1)
                || (desc.contains("与其他干员进驻会客室一起工作时") && workers < 2))
        {
            return false;
        }
        let named = || {
            keyword_text(desc).is_some_and(|name| {
                partners().any(|id| character_name(self.package, id) == Some(name))
            })
        };
        match (room, family) {
            ("MANUFACTURE", _) => {
                !cost.self_cost_eliminate
                    && crate::room_speed::buff_targets_match(&buff.targets, formula)
            }
            ("TRADING", "trade_cost" | "trade_cost&bd2") => false,
            ("TRADING", "trade_ord_long") => cost.long_order_cost,
            ("TRADING", "trade_ord_spd&cost_P" | "trade_ord_limit&cost_P") => named(),
            ("MEETING", "meet_spd&bd") if desc.contains("当与") => named(),
            ("MEETING", "meet_spd&sami") if desc.contains("一起工作时") => {
                partners().any(|id| matches_described_faction(self.package, id, desc))
            }
            _ => true,
        }
    }
}
