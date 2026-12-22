use std::{borrow::Cow, collections::BTreeMap};

use anyhow::{ensure, Context, Result};
use dtnext_data::Package;
use dtnext_rules_base::{
    self as rules, building_skills::{active_buffs, ActiveBuff}, building_timeline::BuildingTickResources,
};
use dtnext_state::{ObjectRow, PlayerState};

use super::{
    current_formula, free_formula, ids, level, orundum, Model, Objective, Options, Production,
    ProductionMode, Room, RoomProduction, GOLD_BAR,
};

fn operator_training<'a>(op: &'a ObjectRow<'_>, key: &str) -> Result<(Cow<'a, str>, i64, i64)> {
    let id = op.get_str("charId").with_context(|| format!("干员实例 {key} 缺少 charId"))?;
    let level = op.get_i64("level").with_context(|| format!("干员 {id} 缺少 level"))?;
    let phase = op.get_i64("evolvePhase").with_context(|| format!("干员 {id} 缺少 evolvePhase"))?;
    Ok((id, level, phase))
}

impl<'a> Model<'a> {
    pub(super) fn operator_buffs(
        &self,
        state: &mut PlayerState,
        key: &str,
        kind: &str,
    ) -> Result<Vec<ActiveBuff>> {
        let op = state.object_row(&["troop", "chars", key])
            .with_context(|| format!("存档缺少干员实例 {key}"))?;
        let (id, level, phase) = operator_training(&op, key)?;
        Ok(active_buffs(self.package, &id, level, phase, kind, false))
    }

    pub(super) fn from_building(
        package: &'a Package,
        options: &'a Options,
        tick: BuildingTickResources<'a>,
        state: &mut PlayerState,
        starting_bars: i64,
        with_details: bool,
    ) -> Result<Self> {
        let formulas = tick.formulas;
        let trading = tick.trading.ok_or_else(|| anyhow::anyhow!("内容包缺少贸易站规则"))?;
        let exp_items: BTreeMap<String, i64> = formulas
            .values()
            .filter_map(|f| {
                let value = package
                    .record("item_table", "ExpItems", &f.item_id)?
                    .i64("GainExp")?;
                (value > 0).then(|| (f.item_id.clone(), value))
            })
            .collect();
        let unlocked: BTreeMap<_, _> = formulas
            .values()
            .filter(|f| {
                free_formula(f)
                    && f.cost_point > 0
                    && f.count > 0
                    && rules::formula_unlock::requirements_satisfied(
                        state,
                        &f.require_rooms,
                        &f.require_stages,
                    )
            })
            .map(|f| (f.formula_id.as_str(), f))
            .collect();
        let gold_formula = unlocked
            .values()
            .find(|f| f.item_id == GOLD_BAR)
            .map(|f| f.formula_id.clone());
        let exp_formula = unlocked
            .values()
            .filter(|f| exp_items.contains_key(&f.item_id))
            .max_by(|a, b| {
                let ratio = |f: &rules::ManufactFormula, cost| {
                    i128::from(exp_items[&f.item_id]) * i128::from(f.count) * i128::from(cost)
                };
                ratio(a, b.cost_point)
                    .cmp(&ratio(b, a.cost_point))
                    .then_with(|| b.formula_id.cmp(&a.formula_id))
            })
            .map(|f| f.formula_id.clone());
        let implicit_auto = Production::Mode(ProductionMode::Auto);
        let default_production = options.default_production.as_ref().or_else(|| {
            (options.objective != Objective::Lmd || options.min_exp > 0).then_some(&implicit_auto)
        });
        let Some(serde_json::Value::Object(slots)) = state.get(&["building", "roomSlots"]) else {
            anyhow::bail!("snapshot needs building.roomSlots");
        };
        let mut rooms = Vec::new();
        let mut locked = options.daily.locked_staff.clone();
        for (id, slot) in slots {
            let kind = slot["roomId"].as_str().unwrap_or_default();
            let occupants = ids(&slot["charInstIds"]);
            let capacity = rules::room_capacity(package, kind, level(&slot)).unwrap_or(0);
            if slot["state"].as_i64() == Some(2)
                && (1..=12).contains(&capacity)
                && matches!(kind, "MANUFACTURE" | "TRADING" | "CONTROL" | "DORMITORY")
                && occupants.len() <= capacity as usize
            {
                let mut production = RoomProduction::default();
                if kind == "MANUFACTURE"
                    && options
                        .orundum
                        .as_ref()
                        .is_none_or(|o| o.manufacture_slot != id)
                {
                    let policy = options.room_production.get(&id).or(default_production);
                    let get_exp = || {
                        exp_formula.clone().ok_or_else(|| {
                            anyhow::anyhow!("no unlocked experience formula for {id}")
                        })
                    };
                    production.enabled = policy.is_some();
                    match policy {
                        None => {
                            if let Some(gold) = &gold_formula {
                                production.options.push(gold.clone());
                                if let Some(original) = current_formula(state, &id)
                                    .filter(|f| f != gold && unlocked.contains_key(f.as_str()))
                                {
                                    production.options.push(original);
                                }
                            }
                        }
                        Some(Production::Mode(ProductionMode::Keep)) => (),
                        Some(Production::Mode(ProductionMode::Gold)) => {
                            production.mandatory = Some(gold_formula.clone().ok_or_else(|| {
                                anyhow::anyhow!("no unlocked free gold bar formula for {id}")
                            })?)
                        }
                        Some(Production::Mode(ProductionMode::Experience)) => {
                            production.mandatory = Some(get_exp()?)
                        }
                        Some(Production::Mode(ProductionMode::Auto)) => {
                            production.options.extend(gold_formula.clone());
                            if let Some(exp) = exp_formula.clone() {
                                if options.objective == Objective::Experience {
                                    production.options.insert(0, exp);
                                } else {
                                    production.options.push(exp);
                                }
                            }
                        }
                        Some(Production::Formula(f)) => {
                            ensure!(
                                unlocked.contains_key(f.formula.as_str()),
                                "room {id}: formula {} is unknown, locked, or costs materials",
                                f.formula
                            );
                            production.mandatory = Some(f.formula.clone());
                        }
                        Some(Production::Formulas(choices)) => {
                            for f in &choices.formulas {
                                ensure!(
                                    unlocked.contains_key(f.as_str()),
                                    "room {id}: formula {f} is unknown, locked, or costs materials"
                                );
                            }
                            production.options = choices.formulas.clone();
                        }
                    }
                }
                let auto_assignment = options.change_staff && !options.locked_rooms.contains(&id);
                if !auto_assignment {
                    locked.extend(occupants.filter(|&id| id > 0));
                }
                rooms.push(Room {
                    id,
                    kind: kind.to_owned(),
                    seats: capacity as usize,
                    production,
                    auto_assignment,
                });
            } else {
                locked.extend(occupants.filter(|&id| id > 0));
            }
        }
        for id in options.room_production.keys() {
            ensure!(
                rooms.iter().any(|r| r.kind == "MANUFACTURE" && &r.id == id),
                "unknown or ineligible manufacturing room: {id}"
            );
        }
        for id in &options.locked_rooms {
            ensure!(
                state.contains(&["building", "roomSlots", id]),
                "unknown locked room: {id}"
            );
        }
        options.daily.validate(&rooms, state)?;
        if let Some(plan) = &options.orundum {
            ensure!(!options.daily.fixed_trades.contains(&plan.trade_slot),
                "搓玉贸易站已锁定接单策略，请选择其他贸易站");
            orundum::validate(plan, options, &rooms, formulas, state, trading)?;
        }
        rooms.sort_by(|a, b| a.id.cmp(&b.id));
        ensure!(
            rooms
                .iter()
                .any(|r| matches!(r.kind.as_str(), "TRADING" | "MANUFACTURE")),
            "请先进入基建并建成至少一间可用的制造站或贸易站，再刷新存档"
        );
        let mut shortlist = BTreeMap::<_, Vec<(i64, usize)>>::new();
        for key in state
            .object_keys(&["building", "chars"])
            .unwrap_or_default()
        {
            let Ok(id) = key.parse::<i64>() else { continue };
            if locked.contains(&id) || id <= 0 {
                continue;
            }
            let Some(op) = state.object_row(&["troop", "chars", &key]) else {
                continue;
            };
            let (char_id, level, phase) = operator_training(&op, &key)?;
            for kind in ["MANUFACTURE", "TRADING", "CONTROL", "DORMITORY"] {
                let skills = active_buffs(package, &char_id, level, phase, kind, false).len();
                shortlist.entry(kind).or_default().push((id, skills));
            }
        }
        let reserve = options.gold_reserve.unwrap_or(starting_bars);
        ensure!(
            (0..=starting_bars).contains(&reserve),
            "gold-reserve must be between 0 and opening gold"
        );
        Ok(Self {
            package,
            formulas: formulas.iter().map(|(id, f)| (id.clone(), f)).collect(),
            tick,
            trading,
            rooms,
            shortlist,
            gold_formula,
            exp_formula,
            reserve,
            delivery_floor: reserve,
            input_capacity: rules::manufact_input_capacity(package)
                .ok_or_else(|| anyhow::anyhow!("内容包缺少制造站投料容量"))?,
            manufact_drone_unit: rules::manufact_reduce_time_unit(package)
                .ok_or_else(|| anyhow::anyhow!("内容包缺少制造站无人机加速参数"))?,
            boost_beam: options.boost_beam,
            drain_natural_drones: options.drain_natural_drones,
            options,
            with_details,
            exp_items,
        })
    }
}
