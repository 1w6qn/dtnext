use std::collections::{BTreeMap, HashMap};

use dtnext_rules_core::prelude::*;

use super::{MoodRates, Roster};
use crate::skills::{buff_group_key, ActiveBuff};
use crate::mood::{
    headcount_relief, keyword_text, matches_described_faction, parse_mood_cost_points,
    parse_mood_eliminate, parse_next_stat_tag, parse_room_wide_relief_points, points_to_scale,
    skill_mood_cost, skill_mood_cost_by, STANDARD_WORK_COST, WORK_BASE_SCALE,
};
use crate::skill_text::character_name;

#[derive(Default)]
pub(super) struct WorkRoom {
    relief: f64,
    penalty: f64,
    eliminate: bool,
    self_cost_eliminate: bool,
    long_order_cost: bool,
    pub(super) personal: BTreeMap<i64, i64>,
    pub(super) production_idle: bool,
    workers: usize,
}

impl WorkRoom {
    pub(super) fn room_scale(&self) -> i64 {
        points_to_scale(self.relief - self.penalty)
    }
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
                if buff.family().is("trade_ord_vodfox") {
                    room.penalty += parse_mood_cost_points(&buff.description).unwrap_or_default();
                } else if let Some(relief) = trade_relief(buff, points) {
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
    pub(super) fn read_work_costs(&mut self, state: &mut PlayerState, scoped: bool) {
        let exclude_activity = crate::skills::ACTIVITY_ROOM_EXCLUSION.enabled(state);
        for (index, info) in self.roster.slots.iter().enumerate() {
            let room = info.room_type.as_str();
            if !matches!(room, "MANUFACTURE" | "TRADING" | "HIRE" | "POWER" | "MEETING" | "RECYCLE") {
                continue;
            }
            self.rooms[index].long_order_cost = room == "TRADING"
                && (!scoped || crate::trading::long_order_mood_applies(state, &info.slot_id));
            let formula = if room == "MANUFACTURE" {
                state
                    .get_str(&["building", "rooms", room, &info.slot_id, "formulaId"])
                    .and_then(|id| crate::room::speed::formula_buff_type(self.package, &id))
            } else {
                None
            };
            for &inst in &info.members {
                let buffs = self.roster.buffs(inst);
                let cost = if self.roster.elapsed_clock_active {
                    let eligible = buffs.iter().filter(|buff| {
                        self.work_skill_applies(index, inst, buff, formula.as_deref())
                    });
                    skill_mood_cost_by(eligible, |buff| match buff.family().as_str() {
                        "hire_spd_cost&clue" if buff.description.contains("每个招募位") => {
                            self.extra_recruit_slots
                        }
                        "manu_formula_spd&cost_bd" => crate::room::speed::capped_stationed_count(
                            &self.roster.slots,
                            &self.roster.char_ids,
                            self.package,
                            &buff.description,
                            exclude_activity,
                        ).unwrap_or_default(),
                        _ => 1,
                    })
                } else {
                    skill_mood_cost(buffs)
                };
                if cost != 0.0 {
                    self.rooms[index].personal.insert(inst, -points_to_scale(cost));
                }
            }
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
                    "MEETING" => crate::clue::collection_blocked(state, self.package, &info.slot_id)?,
                    _ => false,
                };
            }
        }
        Ok(())
    }

    pub(super) fn work_scale(&self, index: usize, inst: i64) -> i64 {
        let cost = &self.rooms[index];
        if cost.eliminate {
            return 0;
        }
        let (base, buff) = self.room_work_scale(index);
        base + buff + cost.personal.get(&inst).copied().unwrap_or_default()
    }

    pub(super) fn room_work_scale(&self, index: usize) -> (i64, i64) {
        let cost = &self.rooms[index];
        let info = &self.roster.slots[index];
        let room = info.room_type.as_str();
        let (mut base, mut buff) = if self.roster.elapsed_clock_active {
            (-STANDARD_WORK_COST, self.control.relief)
        } else {
            (WORK_BASE_SCALE, 0)
        };
        if matches!(room, "MANUFACTURE" | "TRADING") {
            base += if self.roster.elapsed_clock_active {
                self.production_relief(room, cost.workers)
            } else {
                headcount_relief(info.members.len())
            };
        }
        buff += cost.room_scale();
        if !self.roster.elapsed_clock_active {
            return (base, buff);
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
            buff += projection
                .room_ap_costs
                .iter()
                .find(|(name, _)| *name == control_room)
                .map_or(0, |(_, value)| *value);
        }
        (base, buff)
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
                    && crate::room::speed::buff_targets_match(&buff.targets, formula)
            }
            ("TRADING", "trade_cost" | "trade_cost&bd2" | "trade_ord_vodfox") => false,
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
