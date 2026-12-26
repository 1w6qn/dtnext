use std::{cmp::Reverse, collections::BTreeSet};

use anyhow::Result;
use dtnext_rules_base as rules;
use dtnext_state::PlayerState;

use super::super::{current_formula, room_ids, GOLD_BAR};
use super::{shift_ap, skilled_operators, Action, Model, Room, Shift};

// 候补只按估算心情筛选，实际消耗由规则结算。
pub(super) fn relieve(
    model: &Model<'_>,
    state: &mut PlayerState,
    shift: Shift,
    actions: &mut Vec<Action>,
) -> Result<()> {
    let minimum_relief_ap = shift_ap(shift) * 0.8;
    let mut busy = BTreeSet::new();
    for r in model.rooms.iter().filter(|r| r.kind != "DORMITORY") {
        busy.extend(room_ids(state, &r.id));
    }
    let mut relief = Vec::new();
    for r in model
        .rooms
        .iter()
        .filter(|r| r.auto_assignment && matches!(r.kind.as_str(), "TRADING" | "MANUFACTURE"))
    {
        let mut team = room_ids(state, &r.id);
        let changed = actions.iter().find_map(|a| match a {
            Action::Formula(slot, id, _) if *slot == r.id => Some(id.clone()),
            _ => None,
        });
        let recipe = changed.clone().or_else(|| current_formula(state, &r.id));
        let target = if recipe
            .as_ref()
            .and_then(|id| model.formulas.get(id))
            .is_some_and(|f| f.item_id == GOLD_BAR)
        {
            "F_GOLD"
        } else {
            "F_EXP"
        };
        let mut replace = Vec::new();
        for (pos, id) in team.iter().enumerate() {
            if changed.is_some()
                || state
                    .get_f64(&["building", "chars", &id.to_string(), "ap"])
                    .unwrap_or_default()
                    < minimum_relief_ap
            {
                replace.push(pos);
            }
        }
        if replace.is_empty() {
            continue;
        }
        let candidates = replacements(model, state, r, target, minimum_relief_ap, &busy)?;
        if candidates.is_empty() {
            continue;
        }
        for (pos, (_, id)) in replace.into_iter().zip(candidates) {
            team[pos] = id;
            busy.insert(id);
        }
        relief.push(Action::Assign(r.id.clone(), team));
    }
    actions.extend(relief);
    Ok(())
}

fn replacements(
    model: &Model<'_>,
    state: &mut PlayerState,
    room: &Room,
    target: &str,
    minimum_ap: f64,
    busy: &BTreeSet<i64>,
) -> Result<Vec<(Reverse<i64>, i64)>> {
    let mut candidates = Vec::new();
    for id in skilled_operators(model, &room.kind) {
        if busy.contains(&id) {
            continue;
        }
        let key = id.to_string();
        if state
            .get_f64(&["building", "chars", &key, "ap"])
            .unwrap_or_default()
            < minimum_ap
        {
            continue;
        }
        let score = relief_score(model, state, room, target, &key)?;
        if score > 0.0 {
            candidates.push((Reverse((score * 10000.0).round() as i64), id));
        }
    }
    candidates.sort_unstable();
    Ok(candidates)
}

fn relief_score(
    model: &Model<'_>,
    state: &mut PlayerState,
    r: &Room,
    target: &str,
    key: &str,
) -> Result<f64> {
    let mut score = 0.0_f64;
    for b in model.operator_buffs(state, key, &r.kind)? {
        let group = rules::buff_group_key(&b.buff_id);
        if r.kind == "MANUFACTURE" && !b.targets.iter().any(|t| t == target) {
            continue;
        }
        let p = rules::mood::parse_percent_values(&b.description);
        let direct = p.first().copied().unwrap_or_default();
        let benefit = match group {
            "trade_ord_spd"
            | "trade_ord_spd&cost"
            | "trade_ord_spd&limit"
            | "trade_ord_spd&par"
            | "trade_ord_spd_ext"
            | "trade_ord_spd&multiPar"
            | "manu_formula_spd"
            | "manu_formula_spd&cost"
            | "manu_formula_spd&limit&cost"
            | "manu_formula_spd&bd"
            | "manu_prod_spd"
            | "manu_prod_spd&limit&cost" => direct,
            "trade_ord_spd&share" => direct * (r.seats - 1) as f64,
            "trade_ord_spd&dorm&lv" => {
                direct
                    * model
                        .rooms
                        .iter()
                        .filter(|room| room.kind == "DORMITORY")
                        .map(|room| {
                            state
                                .get_i64(&["building", "roomSlots", &room.id, "level"])
                                .unwrap_or_default()
                        })
                        .sum::<i64>() as f64
            }
            "manu_prod_spd&bd" => p.iter().sum(),
            _ => 0.0,
        };
        score = score.max(benefit);
    }
    Ok(score)
}
