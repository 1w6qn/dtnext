mod output;
mod slot;

use std::collections::{HashMap, HashSet};

use dtnext_rules_core::prelude::*;

use super::{
    basic_speed_buff, dorm_level_total, formula_buff_type, gold_context,
    manufacture_formula_speed_scope_enabled, manufacture_trade_gold_scope_enabled, power_links,
    training_assistant, GoldContext, PowerLinks, MANUFACTURE_PARTNER_PRESENCE, ROOM_SPEEDS,
    TRADE_PARTNER_PRESENCE,
};
use crate::skills::ActiveBuff;
use crate::mood::ControlProjection;
use crate::room::RoomSlot;
use crate::skill_text::{character_name, term_member_names};

pub(crate) fn write_from_active(
    state: &mut PlayerState,
    slots: &[RoomSlot],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    pool: &HashMap<String, i64>,
    package: Option<&Package>,
    char_ids: &HashMap<i64, String>,
    control: Option<&ControlProjection>,
    now: i64,
) -> RuleResult<usize> {
    let Some(mut projection) = Projection::read(state, slots, active, pool, package, char_ids, control)
    else {
        return Ok(0);
    };
    let mut written = 0;
    for (room, field, families, per_member) in ROOM_SPEEDS {
        let Some(basic) = basic_speed_buff(projection.package, room) else {
            continue;
        };
        let Some(room_slots) = state.object_keys(&["building", "rooms", room]) else {
            continue;
        };
        // 2.8.01 的“进行加工”按实际开工推算。换班后的新仓容要先于贸易站生效。
        if room == "TRADING" && active.values().flatten().any(|buff| buff.family().is("trade_ord_spd&formula")) {
            let mut types = HashSet::new();
            for (slot, kind) in &projection.formulas {
                if !crate::manufacture::idle(state, projection.package, slot, now)? {
                    types.insert(kind);
                }
            }
            projection.formula_type_count = types.len() as i64;
        }
        let production = (room == "MANUFACTURE").then(|| crate::timeline::ProductionTables::load(projection.package));
        for slot in room_slots {
            if let Some((outcome, training_levels)) =
                projection.room_speed(state, room, &slot, families, basic, per_member)
            {
                if let Some(production) = &production {
                    written += usize::from(crate::manufacture::project_capacity(
                        state, projection.package, &slot, outcome.capacity,
                    )?);
                    written += usize::from(crate::manufacture::refresh_staffing_state(
                        state, &production.formulas, &slot, now,
                    )?);
                }
                written += outcome.write(state, room, &slot, field)?;
                if let Some(levels) = training_levels {
                    written += levels.write(state, &slot)?;
                }
            }
        }
    }
    Ok(written)
}

struct Projection<'a> {
    slots: &'a [RoomSlot],
    active: &'a HashMap<i64, Vec<ActiveBuff>>,
    pool: &'a HashMap<String, i64>,
    package: &'a Package,
    char_ids: &'a HashMap<i64, String>,
    control: Option<&'a ControlProjection>,
    elapsed: bool,
    hire_tired_work: bool,
    trade_partner_presence: bool,
    manufacture_trade_gold_scope: bool,
    manufacture_formula_speed_scope: bool,
    manufacture_partner_presence: bool,
    power_links: PowerLinks<'a>,
    abyssal: Option<AbyssalBonus>,
    training_helpers: HashSet<i64>,
    training_room_level: Option<i64>,
    dorm_levels: i64,
    extra_recruit_slots: i64,
    power_rooms: i64,
    trading_rooms: i64,
    meeting_level_sum: i64,
    formulas: Vec<(&'a str, String)>,
    formula_type_count: i64,
    gold: GoldContext<'a>,
}

impl<'a> Projection<'a> {
    fn read(
        state: &mut PlayerState,
        slots: &'a [RoomSlot],
        active: &'a HashMap<i64, Vec<ActiveBuff>>,
        pool: &'a HashMap<String, i64>,
        package: Option<&'a Package>,
        char_ids: &'a HashMap<i64, String>,
        control: Option<&'a ControlProjection>,
    ) -> Option<Self> {
        // 首次建立基建游标前仍按原规则投影。
        let elapsed = crate::accrue::building_clock(state).is_some();
        let hire_tired_work = crate::accrue::HIRE_TIRED_WORK.enabled(state);
        let trade_partner_presence = TRADE_PARTNER_PRESENCE.enabled(state);
        let manufacture_trade_gold_scope = manufacture_trade_gold_scope_enabled(state);
        let manufacture_formula_speed_scope = manufacture_formula_speed_scope_enabled(state);
        let manufacture_partner_presence = MANUFACTURE_PARTNER_PRESENCE.enabled(state);
        let power_links = package
            .filter(|_| elapsed)
            .map(|package| power_links(slots, active, char_ids, package))
            .unwrap_or_default();
        let abyssal = control
            .filter(|_| elapsed || crate::mood::control_static_skill_scope_enabled(state))
            .and_then(|projection| projection.abyssal_manufacture)
            .zip(package)
            .map(|((per, cap), package)| {
                AbyssalBonus::from_manufacture(package, slots, char_ids, per, cap)
            });
        let (training_helpers, training_room_level) = training_rooms(state, slots, elapsed);
        let package = package?;
        let dorm_levels = dorm_level_total(slots);
        let extra_recruit_slots = crate::resource_points::extra_recruit_slots(state, slots);
        let power_rooms = slots
            .iter()
            .filter(|slot| slot.room_type == "POWER")
            .count() as i64
            + power_links.extra_facilities;
        let trading_rooms = slots
            .iter()
            .filter(|slot| slot.room_type == "TRADING")
            .count() as i64;
        let meeting_level_sum = slots
            .iter()
            .filter(|slot| slot.room_type == "MEETING")
            .map(|slot| slot.level)
            .sum();
        let formulas = manufacture_formulas(state, slots, package);
        let gold_lines = formulas.iter().filter(|(_, kind)| kind == "M_GOLD").count() as i64;
        let gold = gold_context(state, package, slots, active, char_ids, gold_lines);
        Some(Self {
            slots,
            active,
            pool,
            package,
            char_ids,
            control,
            elapsed,
            hire_tired_work,
            trade_partner_presence,
            manufacture_trade_gold_scope,
            manufacture_formula_speed_scope,
            manufacture_partner_presence,
            power_links,
            abyssal,
            training_helpers,
            training_room_level,
            dorm_levels,
            extra_recruit_slots,
            power_rooms,
            trading_rooms,
            meeting_level_sum,
            formulas,
            formula_type_count: 0,
            gold,
        })
    }
}

struct AbyssalBonus {
    per_member: f64,
    cap: f64,
    names: Vec<String>,
}

impl AbyssalBonus {
    fn from_manufacture(
        package: &Package,
        slots: &[RoomSlot],
        char_ids: &HashMap<i64, String>,
        per: f64,
        cap: f64,
    ) -> Self {
        let names = term_member_names(package, "cc.g.abyssal");
        let matches = slots
            .iter()
            .filter(|slot| slot.room_type == "MANUFACTURE")
            .flat_map(|slot| &slot.members)
            .filter_map(|inst| char_ids.get(inst))
            .filter(|id| {
                character_name(package, id)
                    .is_some_and(|name| names.iter().any(|known| known == name))
            })
            .count();
        Self {
            per_member: per * matches as f64,
            cap,
            names,
        }
    }
}

fn training_rooms(
    state: &mut PlayerState,
    slots: &[RoomSlot],
    elapsed: bool,
) -> (HashSet<i64>, Option<i64>) {
    if !elapsed {
        return (HashSet::new(), None);
    }
    let mut training = slots.iter().filter(|slot| slot.room_type == "TRAINING");
    let helpers = training
        .clone()
        .filter_map(|slot| training_assistant(state, &slot.slot_id, &slot.members))
        .collect();
    let level = match (training.next(), training.next()) {
        (None, _) => Some(0),
        (Some(slot), None) => Some(slot.level),
        _ => None,
    };
    (helpers, level)
}

fn manufacture_formulas<'a>(
    state: &mut PlayerState,
    slots: &'a [RoomSlot],
    package: &Package,
) -> Vec<(&'a str, String)> {
    slots.iter().filter(|slot| slot.room_type == "MANUFACTURE").filter_map(|slot| {
        let id = state.get_str(&["building", "rooms", "MANUFACTURE", &slot.slot_id, "formulaId"])?;
        Some((slot.slot_id.as_str(), formula_buff_type(package, &id)?))
    }).collect()
}
