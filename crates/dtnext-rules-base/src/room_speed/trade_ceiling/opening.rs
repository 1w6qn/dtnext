use super::{
    character_name, durin_provider_lines, gold_line_provider_value, ActiveBuff, HashSet, Operator,
    Package, PlayerState, RoomSlot,
};
use crate::building_timeline::ProductionTables;
use crate::trading::named_order_limit;

pub(super) struct Opening {
    pub(super) fixed: HashSet<i64>,
    pub(super) saved_speed: f64,
    pub(super) level: i64,
    pub(super) base_limit: i64,
}

impl Opening {
    pub(super) fn read(
        package: &Package,
        state: &mut PlayerState,
        slots: &[RoomSlot],
        limit: i64,
    ) -> Option<Self> {
        let fixed: HashSet<_> = slots
            .iter()
            .filter(|slot| {
                !matches!(
                    slot.room_type.as_str(),
                    "MANUFACTURE" | "TRADING" | "CONTROL" | "DORMITORY"
                )
            })
            .flat_map(|slot| slot.members.iter().copied())
            .collect();
        let mut saved_speed = 0.0_f64;
        let mut level = 0;
        for slot in slots.iter().filter(|slot| slot.room_type == "TRADING") {
            if slot.level > 3 || slot.members.len() > 3 {
                return None;
            }
            level = level.max(slot.level);
            let speed = state
                .get_f64(&[
                    "building",
                    "rooms",
                    "TRADING",
                    &slot.slot_id,
                    "buff",
                    "speed",
                ])
                .unwrap_or_default();
            let imported_limit = state.get_i64_or_zero(&[
                "building",
                "rooms",
                "TRADING",
                &slot.slot_id,
                "buff",
                "limit",
            ]);
            if speed <= -1.0 || imported_limit > limit {
                return None;
            }
            saved_speed = saved_speed.max(speed);
        }
        let base_limit = ProductionTables::load(package).trading?.order_limit(level);
        Some(Self {
            fixed,
            saved_speed,
            level,
            base_limit,
        })
    }
}

pub(super) struct Roster {
    pub(super) members: Vec<(i64, String, Vec<ActiveBuff>)>,
    pub(super) central: Vec<ActiveBuff>,
    pub(super) unknown: bool,
    pub(super) gold: i64,
}

impl Roster {
    pub(super) fn read(
        package: &Package,
        state: &mut PlayerState,
        slots: &[RoomSlot],
        opening: &Opening,
    ) -> Option<Self> {
        let mut members = Vec::new();
        let mut central = Vec::new();
        let mut unknown = false;
        let mut lines = slots
            .iter()
            .filter(|slot| slot.room_type == "MANUFACTURE")
            .count() as i64;
        for key in state.object_keys(&["troop", "chars"])? {
            let inst = key.parse::<i64>().ok()?;
            let operator = Operator::read(state, &key)?;
            let skills = |room| operator.buffs(package, room, false, true);
            if opening.fixed.contains(&inst) {
                members.push((inst, operator.id, Vec::new()));
                continue;
            }
            central.extend(skills("CONTROL").into_iter().filter(|b| {
                named_order_limit(b).is_some() || crate::mood::control_trade_limit(b) > 0
            }));
            let buffs = skills("TRADING");
            unknown |= character_name(package, &operator.id).is_none();
            lines += durin_provider_lines(&buffs, i64::MAX);
            members.push((inst, operator.id, buffs));
        }
        if slots
            .iter()
            .flat_map(|slot| &slot.members)
            .any(|id| !members.iter().any(|r| r.0 == *id))
        {
            return None;
        }
        // 假定所有制造站生产赤金，提供者全部在岗且额外产线均可跨站使用。
        let gold = lines
            + members
                .iter()
                .flat_map(|r| &r.2)
                .filter(|b| b.buff_id.starts_with("trade_ord_line_gold"))
                .map(|b| gold_line_provider_value(&b.description, lines))
                .sum::<i64>();
        Some(Self {
            members,
            central,
            unknown,
            gold,
        })
    }
}
