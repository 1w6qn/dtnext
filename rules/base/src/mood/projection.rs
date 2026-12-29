mod center;
mod work;

use std::collections::{BTreeMap, HashMap, HashSet};

use dtnext_rules_core::prelude::*;

use super::dorm::{
    dorm_bonuses, dorm_census, dorm_control, dorm_scale, write_dorm_projection, DormControl,
    DormInfo,
};
use super::cost::write_room_ap_cost;
use super::{
    manufacture_self_cost_elimination_fix_enabled, points_to_scale, read_building_ap,
    work_consumes, MoodOutcome, MoodProjection, MAX_AP, STANDARD_WORK_COST,
};
use crate::skills::{ActiveBuff, Operator, ACTIVITY_ROOM_EXCLUSION, BUILDING_TABLE};
use crate::room::RoomSlot;
use center::ControlMood;
use work::WorkRoom;

pub(super) fn project_mood(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<Option<MoodProjection>> {
    let Some(roster) = Roster::read(state, package) else {
        return Ok(None);
    };
    let mut rates = MoodRates::project_rooms(state, package, now, &roster)?;
    if state.object_len(&["building", "chars"]).is_none() {
        return Ok(None);
    }

    let scoped_trade_mood = crate::trading::LONG_ORDER_MOOD.enabled(state);
    if scoped_trade_mood {
        // 先锁定下一单，再据其内容计算下一段心情费率。
        rates.refresh_outputs(state)?;
    }
    rates.read_work_costs(state, scoped_trade_mood);
    let hire_idle_mood = crate::accrue::HIRE_IDLE_MOOD.enabled(state);
    rates.read_production_idle(state)?;

    let outcome = rates.write_scales(state, hire_idle_mood)?;
    rates.write_room_costs(state)?;
    if !scoped_trade_mood {
        rates.refresh_outputs(state)?;
    }
    Ok(Some(MoodProjection {
        outcome,
        active: roster.active,
        slots: roster.slots,
        elapsed_clock_active: roster.elapsed_clock_active,
    }))
}

struct Roster {
    slots: Vec<RoomSlot>,
    assigned: HashMap<i64, usize>,
    working: HashSet<i64>,
    char_ids: HashMap<i64, String>,
    active: HashMap<i64, Vec<ActiveBuff>>,
    elapsed_clock_active: bool,
    self_cost_elimination_fix: bool,
}

impl Roster {
    fn read(state: &mut PlayerState, package: &Package) -> Option<Self> {
        let slots = RoomSlot::for_mood(state)?;
        let mut assigned = HashMap::new();
        for (index, slot) in slots.iter().enumerate() {
            for &inst in &slot.members {
                assigned.insert(inst, index);
            }
        }

        let mut working = HashSet::new();
        let mut char_ids: HashMap<i64, String> = HashMap::new();
        let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
        let elapsed_clock_active = crate::accrue::building_clock(state).is_some();
        let self_cost_elimination_fix =
            elapsed_clock_active && manufacture_self_cost_elimination_fix_enabled(state);
        let mut insts: Vec<i64> = assigned.keys().copied().collect();
        insts.sort_unstable();
        for inst in insts {
            let room_type = slots[assigned[&inst]].room_type.as_str();
            let key = inst.to_string();
            let Some(operator) = Operator::read(state, &key) else {
                continue;
            };
            let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
            // 涣散干员在宿舍仍可提供恢复。
            let dispersed = ap <= 0.0 && room_type != "DORMITORY";
            active.insert(inst, operator.buffs(package, room_type, dispersed));
            if !dispersed {
                working.insert(inst);
            }
            char_ids.insert(inst, operator.id);
        }
        Some(Self {
            slots,
            assigned,
            working,
            char_ids,
            active,
            elapsed_clock_active,
            self_cost_elimination_fix,
        })
    }

    fn buffs(&self, inst: i64) -> &[ActiveBuff] {
        self.active
            .get(&inst)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}

struct MoodRates<'a> {
    package: &'a Package,
    now: i64,
    roster: &'a Roster,
    building: Option<Record<'a>>,
    resources: HashMap<String, i64>,
    extra_recruit_slots: i64,
    dorm_control: DormControl,
    dorms: BTreeMap<String, DormInfo>,
    control: ControlMood,
    rooms: Vec<WorkRoom>,
}

impl<'a> MoodRates<'a> {
    fn project_rooms(
        state: &mut PlayerState,
        package: &'a Package,
        now: i64,
        roster: &'a Roster,
    ) -> RuleResult<Self> {
        let dorm_control = dorm_control(
            package,
            &roster.slots,
            &roster.assigned,
            &roster.active,
            roster.elapsed_clock_active,
        );
        let mut rooms = roster.work_rooms();
        let activity_room_exclusion = ACTIVITY_ROOM_EXCLUSION.enabled(state);
        let census = dorm_census(
            activity_room_exclusion,
            &roster.slots,
            &roster.char_ids,
            &roster.active,
            roster.elapsed_clock_active,
        );
        let resources = crate::resource_points::resource_pool_from_active(
            state,
            &roster.slots,
            &roster.active,
            Some(package),
        )?;
        if roster.elapsed_clock_active {
            roster.apply_trade_relief(&mut rooms, &resources);
        }
        let extra_recruit_slots = crate::resource_points::extra_recruit_slots(state, &roster.slots);
        let dorms = dorm_bonuses(state, package, now, census, &resources, extra_recruit_slots)?;
        let building = package.root(BUILDING_TABLE);
        let control = roster.project_control(
            state,
            package,
            building,
            dorm_control.global,
            activity_room_exclusion,
            &resources,
        )?;
        Ok(Self {
            package,
            now,
            roster,
            building,
            resources,
            extra_recruit_slots,
            dorm_control,
            dorms,
            control,
            rooms,
        })
    }

    fn refresh_outputs(&self, state: &mut PlayerState) -> RuleResult {
        let roster = self.roster;
        let control = self.control.projection.as_ref();
        // 速度技能可能依赖刚重算的订单上限。
        crate::trading::apply_trade_limit_projection(
            state,
            &roster.slots,
            &roster.active,
            &roster.char_ids,
            self.package,
            control,
        )?;
        crate::room::speed::write_from_active(
            state,
            &roster.slots,
            &roster.active,
            &self.resources,
            Some(self.package),
            &roster.char_ids,
            control,
            self.now,
        )?;
        if roster.elapsed_clock_active {
            crate::trading::prepare_fixed_orders(state, self.package, self.now)?;
        }
        Ok(())
    }

    fn write_room_costs(&self, state: &mut PlayerState) -> RuleResult {
        for (slot_id, dorm) in &self.dorms {
            write_dorm_projection(state, slot_id, dorm, self.dorm_control.global)?;
        }
        crate::workshop::apply_workshop_projection(state, self.package)?;
        for (index, info) in self.roster.slots.iter().enumerate() {
            let costs = &self.rooms[index];
            write_room_ap_cost(state, info, costs.room_scale(), &costs.personal)?;
            let room = info.room_type.as_str();
            let slot = info.slot_id.as_str();
            if self.roster.elapsed_clock_active && matches!(room, "MANUFACTURE" | "TRADING")
                && state.contains(&["building", "rooms", room, slot])
            {
                // 停工时干员实际心情不变，房间仍展示开工后的基础值与公共加成。
                let (base, buff) = self.room_work_scale(index);
                state.set_i64(&["building", "rooms", room, slot, "display", "base"], base)?;
                state.set_i64(&["building", "rooms", room, slot, "display", "buff"], buff)?;
                let ap_cost = if room == "MANUFACTURE" { base + buff } else { 0 };
                state.set_i64(&["building", "rooms", room, slot, "apCost"], ap_cost)?;
            }
        }
        Ok(())
    }

    fn write_scales(
        &self,
        state: &mut PlayerState,
        hire_idle_mood: bool,
    ) -> RuleResult<MoodOutcome> {
        let mut outcome = MoodOutcome::default();
        let mut pending = Vec::new();
        if let Some(rows) = state.object_rows(&["building", "chars"]) {
            for (key, row) in rows {
                let Ok(inst) = key.parse::<i64>() else {
                    continue;
                };
                outcome.considered += 1;
                let stored = row.get_i64("changeScale").unwrap_or_default();
                if stored != 0 || self.roster.assigned.contains_key(&inst) {
                    pending.push((key.clone(), inst, stored));
                }
            }
        }
        pending.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        for (key, inst, stored) in pending {
            let scale = self.scale(state, inst, hire_idle_mood)?;
            if stored != scale {
                state
                    .set_i64(&["building", "chars", &key, "changeScale"], scale)
                    .map_err(|err| RuleError::internal(err.to_string()))?;
                outcome.changed += 1;
            }
        }
        Ok(outcome)
    }

    fn scale(&self, state: &mut PlayerState, inst: i64, hire_idle_mood: bool) -> RuleResult<i64> {
        let roster = self.roster;
        let Some(&index) = roster.assigned.get(&inst) else {
            return Ok(0);
        };
        let info = &roster.slots[index];
        let slot_id = &info.slot_id;
        Ok(match info.room_type.as_str() {
            "CONTROL" if self.control.enabled => self.control_scale(state, inst),
            "RECYCLE" if crate::recycle::working(state, self.package, slot_id, self.now)? => {
                -STANDARD_WORK_COST + self.control.relief
                    + self.rooms[index].personal.get(&inst).copied().unwrap_or_default()
            }
            "TRAINING" if roster.elapsed_clock_active => self.training_scale(state, info, inst),
            "DORMITORY" => dorm_scale(
                state,
                self.package,
                info,
                inst,
                &roster.char_ids,
                self.dorms.get(slot_id),
                &self.dorm_control,
            )?,
            "WORKSHOP" if roster.elapsed_clock_active => 0,
            "MANUFACTURE" | "TRADING" | "MEETING" if self.rooms[index].production_idle => 0,
            "HIRE"
                if hire_idle_mood
                    && crate::accrue::hire_stock_full(state, self.package, slot_id)? =>
            {
                0
            }
            room_type if work_consumes(room_type) => self.work_scale(index, inst),
            _ => 0,
        })
    }

    fn training_scale(&self, state: &mut PlayerState, info: &RoomSlot, inst: i64) -> i64 {
        let Some(buffs) = self.roster.active.get(&inst) else {
            return 0;
        };
        let cost = crate::room::speed::training_mood_cost(
            state,
            self.package,
            &info.slot_id,
            &info.members,
            inst,
            buffs,
        );
        if cost == 0.0 {
            0
        } else {
            -points_to_scale(cost) + self.control.relief
        }
    }
}
