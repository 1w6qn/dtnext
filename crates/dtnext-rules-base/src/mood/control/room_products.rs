use std::collections::{BTreeMap, HashMap};

use dtnext_rules_core::prelude::*;

use super::{faction_matcher, parse_faction_term, parse_percent_values};
use crate::building_skills::{buff_group_key, ActiveBuff};
use crate::mood::{parse_next_stat_tag, parse_vup_values};
use crate::room::RoomSlot;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct ControlRoomProducts {
    pub speed: f64,
    pub gold_speed: f64,
    pub experience_speed: f64,
    pub order_limit: i64,
}

pub(in super::super) fn room_product_family(
    buff: &ActiveBuff,
    local_trade_threshold: bool,
) -> Option<&'static str> {
    match buff_group_key(&buff.buff_id) {
        "control_mp_psk" | "control_prod_fraction" | "control_bd_spd" => Some("MANUFACTURE"),
        "control_tra_limit&spd" | "control_tra_limit&spd2" => Some("TRADING"),
        "control_tra_limit&spd3" if local_trade_threshold => Some("TRADING"),
        _ => None,
    }
}

fn member_order_limit(description: &str) -> i64 {
    description
        .split_once("订单上限")
        .and_then(|(_, tail)| parse_next_stat_tag(tail))
        .map_or(0, |(_, value)| value as i64)
}

/// 仅逐人累加的中枢技能影响订单数。三人门槛技能只加速。
pub(crate) fn control_trade_limit(buff: &ActiveBuff) -> i64 {
    if room_product_family(buff, false) == Some("TRADING") {
        member_order_limit(&buff.description)
    } else {
        0
    }
}

pub(in super::super) fn control_room_products(
    slots: &[RoomSlot],
    control_members: &[(i64, String)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
    package: &Package,
    local_trade_threshold: bool,
    select_highest_per_family: bool,
) -> HashMap<String, ControlRoomProducts> {
    let source = product_buffs(
        control_members,
        active,
        local_trade_threshold,
        select_highest_per_family,
    );
    let modifiers: Vec<_> = source
        .into_iter()
        .filter_map(|buff| {
            let target = room_product_family(buff, local_trade_threshold)?;
            let desc = buff.description.as_str();
            let (kind, term) = parse_faction_term(desc)?;
            Some((target, faction_matcher(package, kind, term), buff))
        })
        .collect();
    if modifiers.is_empty() {
        return HashMap::new();
    }
    let mut result = HashMap::new();
    for slot in slots {
        let mut products = ControlRoomProducts::default();
        for (target, matches, buff) in &modifiers {
            if slot.room_type != *target {
                continue;
            }
            let count = slot
                .members
                .iter()
                .filter_map(|inst| char_ids.get(inst))
                .filter(|id| matches(id))
                .count();
            if count == 0 {
                continue;
            }
            products.apply(buff, count);
        }
        if products != ControlRoomProducts::default() {
            result.insert(slot.slot_id.clone(), products);
        }
    }
    result
}

fn product_buffs<'a>(
    control_members: &[(i64, String)],
    active: &'a HashMap<i64, Vec<ActiveBuff>>,
    local_trade_threshold: bool,
    select_highest_per_family: bool,
) -> Vec<&'a ActiveBuff> {
    if !select_highest_per_family {
        return control_members
            .iter()
            .filter_map(|(inst, _)| active.get(inst))
            .flatten()
            .collect();
    }
    let mut selected = BTreeMap::<(i64, &str), &ActiveBuff>::new();
    for (inst, _) in control_members {
        for buff in active.get(inst).into_iter().flatten() {
            if room_product_family(buff, local_trade_threshold).is_none() {
                continue;
            }
            let key = (*inst, buff.family().as_str());
            selected
                .entry(key)
                .and_modify(|previous| {
                    if (buff.cond_phase, buff.cond_level, buff.buff_id.as_str())
                        > (
                            previous.cond_phase,
                            previous.cond_level,
                            previous.buff_id.as_str(),
                        )
                    {
                        *previous = buff;
                    }
                })
                .or_insert(buff);
        }
    }
    selected.into_values().collect()
}

impl ControlRoomProducts {
    fn apply(&mut self, buff: &ActiveBuff, count: usize) {
        let desc = &buff.description;
        let percents = parse_percent_values(desc);
        let Some(speed) = percents.first() else {
            return;
        };
        if buff_group_key(&buff.buff_id) == "control_tra_limit&spd3" {
            let need = parse_vup_values(desc).first().copied().unwrap_or(0.0);
            if need > 0.0 && count as f64 >= need {
                self.speed += speed;
            }
            return;
        }
        if buff.buff_id.starts_with("control_mp_psk") {
            self.experience_speed += speed * count as f64;
            self.gold_speed += percents.get(1).copied().unwrap_or(0.0) * count as f64;
        } else {
            self.speed += speed * count as f64;
        }
        self.order_limit = self
            .order_limit
            .saturating_add(member_order_limit(desc).saturating_mul(count as i64));
    }
}
