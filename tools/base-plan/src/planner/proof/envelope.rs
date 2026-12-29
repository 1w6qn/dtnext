//! 取仓容、赤金收支与生产工时松弛的交集。

mod ceiling;
mod opening;
mod premiums;
mod terminal;

use ceiling::{CeilingPlan, keep_best_cash, PairEvidence};
pub(super) use ceiling::Ceiling;
pub(super) use premiums::legacy_cases_for_fixed_station;

use super::*;
use std::cell::{Cell, RefCell};

mod production;
mod trade;

fn terminal_new_premium_cash_floor(target: i64, base: i128, bonus: i128) -> Option<i64> {
    if bonus <= 0 { return None; }
    let lacking = i128::from(target).checked_sub(base)?.max(0);
    let needed = lacking.checked_add(bonus - 1)?.checked_div(bonus)?;
    i64::try_from(needed).ok()
}
/// 主目标打平时仍可能靠次级指标胜出。
fn cash_floor_for_primary_tie(
    incumbent: i128, experience_upper: i64, weights: (i128, i128),
) -> Option<i64> {
    let (lmd_weight, exp_weight) = weights;
    if lmd_weight <= 0 || exp_weight < 0 { return None; }
    let left = incumbent.checked_sub(exp_weight.checked_mul(i128::from(experience_upper))?)?;
    let rounded_up = left.div_euclid(lmd_weight).checked_add(i128::from(left.rem_euclid(lmd_weight) != 0))?;
    i64::try_from(rounded_up.max(0)).ok()
}
fn round_experience_upper(value: i64, quantum: i64) -> i64 {
    if quantum <= 1 { return value; }
    value.checked_sub(value.rem_euclid(quantum)).unwrap_or(value)
}

pub(super) struct Envelope {
    lmd: i64,
    trade_capacity: Vec<(String, i64)>,
    factories: Vec<Factory>,
    premium: i64,
    imported_premium: i64,
    imported_unit_orders: bool,
    price: i64,
    long_bonus: Option<i64>,
    pub(super) long_orders: Option<rules::trading::LongOrderBound>,
    pub(super) role_free_root_premium_upper: Cell<Option<i64>>,
    tried_role_free_root_premium_upper: Cell<bool>,
    weights: (i128, i128),
    pub(super) work: Option<work::Work>,
    pub(super) work_unavailable: Option<String>,
}

struct Factory {
    id: String,
    bars_per_visit: i64,
    exp_per_visit: i64,
    // With no recipe action, the existing queue is consumed before the first
    // supplement. A later visit can add at most input_capacity batches.
    fixed_batch: Option<(i64, i64)>,
}

impl Factory {
    fn limit(&self, state: &mut PlayerState, visits: i64, input: i64) -> (i64, i64) {
        let exp = self.exp_per_visit.saturating_mul(visits);
        let bars = self.bars_per_visit.saturating_mul(visits);
        let Some((bar_batch, exp_batch)) = self.fixed_batch else {
            return (bars, exp);
        };
        let room = [
            "building",
            "rooms",
            "MANUFACTURE",
            self.id.as_str(),
            "remainSolutionCnt",
        ];
        let queued = state.get_i64(&room).unwrap_or(0).max(0);
        let batches = queued.saturating_add(input.max(0).saturating_mul(visits.saturating_sub(1)));
        (
            bars.min(bar_batch.saturating_mul(batches)),
            exp.min(exp_batch.saturating_mul(batches)),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CashBand {
    pub(super) min_exp: i64,
    pub(super) max_exp: i64,
    pub(super) lmd_upper: i64,
}

/// 开场收益可能破坏经验整批对齐。各松弛分别取经验上界达到 x 的最高龙门币，再取交集。
fn cash_bands(
    work: &BTreeMap<i64, i64>,
    recipe: Option<&BTreeMap<i64, i64>>,
    floor: i64,
) -> Option<Vec<CashBand>> {
    let &work_max = work.last_key_value()?.0;
    let max = if let Some(map) = recipe {
        work_max.min(*map.last_key_value()?.0)
    } else {
        work_max
    };
    if floor > max || work.len().checked_add(recipe.map_or(0, BTreeMap::len))? > 2048 {
        return None;
    }
    let suffix = |map: &BTreeMap<i64, i64>| {
        let mut cash = i64::MIN;
        let mut out = map.iter().rev().map(|(&xp, &v)| {
            cash = cash.max(v);
            (xp, cash)
        }).collect::<Vec<_>>();
        out.reverse();
        out
    };
    let work_suffix = suffix(work);
    let recipe_suffix = recipe.map(suffix);
    let lookup = |curve: &[(i64, i64)], xp| {
        curve.get(curve.partition_point(|&(e, _)| e < xp)).map(|&(_, v)| v)
    };
    let mut endpoints: BTreeSet<i64> = work.range(floor..=max).map(|(&xp, _)| xp).collect();
    if let Some(map) = recipe {
        endpoints.extend(map.range(floor..=max).map(|(&xp, _)| xp));
    }
    endpoints.insert(max);
    let mut start = floor;
    let mut bands: Vec<CashBand> = Vec::new();
    for end in endpoints {
        let mut cash = lookup(&work_suffix, end)?;
        if let Some(other) = recipe_suffix.as_ref() {
            cash = cash.min(lookup(other, end)?);
        }
        if let Some(previous) = bands.last_mut().filter(|prev| prev.lmd_upper == cash) {
            previous.max_exp = end;
        } else {
            bands.push(CashBand { min_exp: start, max_exp: end, lmd_upper: cash });
        }
        if end == max { break; }
        start = end.checked_add(1)?;
    }
    Some(bands)
}

struct TerminalPremiumFloor {
    with_legacy: i64,
    outside_legacy_room: Option<(String, i64)>,
}

impl Envelope {
    /// 经验按相对初始库存的增量计算。无额外材料消耗时，只有整批生产能改变经验物品数量。
    pub(super) fn experience_quantum(&self, model: &Model<'_>) -> i64 {
        if model.exp_items.contains_key(GOLD_BAR) || model.exp_items.contains_key(LMD) {
            return model.experience_quantum();
        }
        self.work.as_ref().and_then(work::Work::experience_batch_quantum)
            .unwrap_or_else(|| model.experience_quantum())
    }

    pub(super) fn new(
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
    ) -> Option<Self> {
        let start = shifts.first()?.start;
        let opts = model.options;
        if opts.uses_drones_or_orundum() {
            return None;
        }
        let mut occupants = BTreeSet::new();
        for slot in state.object_keys(&["building", "roomSlots"])? {
            if state
                .get_i64(&["building", "roomSlots", &slot, "completeConstructTime"])
                .is_some_and(|t| t > start)
                || room_ids(state, &slot)
                    .into_iter()
                    .any(|i| i > 0 && !occupants.insert(i))
            {
                return None;
            }
        }
        let warehouse = dtnext_rules_core::ext::ext_get_i64(state, &["building", "manufactureWarehouseAt"])
            .is_some_and(|t| t <= start);
        let mut factory = BTreeMap::new();
        let mut trade = BTreeMap::new();
        let mut stock_limit = 0;
        let rate = model.trading.gold_rate;
        // 没有零交付技能时，可直接给每根赤金定价。
        let mut free_orders = false;
        let mut two_bar_special = false;
        for key in state.object_keys(&["troop", "chars"])? {
            for b in model.operator_buffs(state, &key, "TRADING").ok()? {
                free_orders |= b.buff_id.starts_with("trade_ord_pepe");
                two_bar_special |= b.buff_id.starts_with("trade_ord_closure");
            }
        }
        let weights = match opts.objective {
            Objective::Lmd => (1, 0),
            Objective::Experience => (0, 1),
            Objective::Balanced => (i128::from(opts.lmd_weight), i128::from(opts.exp_weight)),
        };
        let mut bounds = Self {
            lmd: 0,
            trade_capacity: Vec::new(),
            factories: Vec::new(),
            premium: 0,
            imported_premium: 0,
            imported_unit_orders: false,
            price: rate,
            long_orders: None,
            role_free_root_premium_upper: Cell::new(None),
            tried_role_free_root_premium_upper: Cell::new(false),
            long_bonus: (!free_orders
                && !two_bar_special
                && model.trading.fixed_order_payouts_fit_bar_values())
                .then_some(0),
            weights,
            work: None,
            work_unavailable: None,
        };
        for r in &model.rooms {
            let id = r.id.as_str();
            match r.kind.as_str() {
                "MANUFACTURE" => {
                    if dtnext_rules_core::ext::ext_get(state, &["building", "manufactureReservations", id])
                        .is_some()
                    {
                        return None;
                    }
                    let room = state.get(&["building", "rooms", "MANUFACTURE", id])?;
                    let current_bonus = room["buff"]["capacity"].as_i64().unwrap_or(0);
                    let capacity = room["capacity"].as_i64().map_or(0, |total| total - current_bonus);
                    let extra = factory.entry(r.seats).or_insert_with(|| {
                        rules::room::speed::manufacture_capacity_bonus_bound(
                            model.package,
                            state,
                            r.seats,
                        )
                    });
                    let input = model
                        .input_capacity
                        .max(room["remainSolutionCnt"].as_i64().unwrap_or(0));
                    let current = current_formula(state, id);
                    let mut exp = 0;
                    let mut bars = 0;
                    for recipe in current
                        .iter()
                        .chain(&r.production.options)
                        .chain(&r.production.mandatory)
                    {
                        let f = model.formulas.get(recipe)?;
                        if !free_formula(f) {
                            return None;
                        }
                        // 无法界定仓容时仍受排产份数限制。一次换方会先结清旧库存。
                        let mut batches = input;
                        if warehouse && capacity > 0 && f.output_weight > 0 {
                            if let Some(bonus) = *extra {
                                let bonus = bonus.max(current_bonus);
                                batches =
                                    batches.min(capacity.saturating_add(bonus) / f.output_weight);
                            }
                        }
                        let count = batches.saturating_mul(f.count.max(0));
                        exp = exp.max(
                            count.saturating_mul(*model.exp_items.get(&f.item_id).unwrap_or(&0)),
                        );
                        if f.item_id == GOLD_BAR {
                            bars = bars.max(count);
                        }
                    }
                    let fixed_batch = (r.production.options.is_empty()
                        && r.production.mandatory.is_none())
                    .then(|| current.as_ref().and_then(|id| model.formulas.get(id)))
                    .flatten()
                    .map(|f| {
                        let n = f.count.max(0);
                        let bar = if f.item_id == GOLD_BAR { n } else { 0 };
                        (
                            bar,
                            n.saturating_mul(*model.exp_items.get(&f.item_id).unwrap_or(&0)),
                        )
                    });
                    bounds.factories.push(Factory {
                        id: id.to_owned(),
                        bars_per_visit: bars,
                        exp_per_visit: exp,
                        fixed_batch,
                    });
                }
                "TRADING" => {
                    let level = state.get_i64(&["building", "roomSlots", id, "level"])?;
                    let &(limit, gain) = trade
                        .entry((level, r.seats))
                        .or_insert_with(|| {
                            rules::trading::order_envelope(
                                model.package,
                                state,
                                model.trading,
                                level,
                                r.seats,
                            )
                        })
                        .as_ref()?;
                    let room = state.get(&["building", "rooms", "TRADING", id])?;
                    let stock = room["stock"].as_array()?;
                    let pending = dtnext_rules_core::ext::ext_get(state, &["building", "pendingTrade", id]);
                    let mut imported = 0;
                    for order in stock.iter().chain(pending.iter()) {
                        if let Some(o) = gold_order(id, order) {
                            imported = imported.max(o.lmd);
                            // Imported orders are available without new work, but
                            // still consume their listed gold. Only their extra
                            // payout can be added to the gold conversion bound.
                            let extra = o.lmd.saturating_sub(o.cost.saturating_mul(rate)).max(0);
                            bounds.imported_premium = bounds.imported_premium.checked_add(extra)?;
                            bounds.imported_unit_orders |= o.cost == 1;
                        }
                    }
                    let peak = gain.max(imported);
                    if let Some(bonus) = &mut bounds.long_bonus {
                        *bonus = (*bonus).max(gain - rate.checked_mul(4)?);
                    }
                    let slots = limit
                        .max(room["stockLimit"].as_i64().unwrap_or(0))
                        .max(stock.len() as i64);
                    stock_limit = stock_limit.max(slots);
                    let cash_capacity = slots.saturating_mul(peak);
                    bounds.lmd = bounds.lmd.saturating_add(cash_capacity);
                    bounds.trade_capacity.push((id.to_owned(), cash_capacity));
                    // 普通/违约订单按实耗赤金计价，长单至少耗四根。两根赤金的
                    // 特殊单至多支付三根的价值。低汇率下固定收益可能更高，放弃折价。
                    let premium = if !model.trading.fixed_order_payouts_fit_bar_values() {
                        peak
                    } else if free_orders {
                        rate.checked_mul(2)?.max(gain - rate.checked_mul(4)?)
                    } else {
                        bounds.price = bounds.price.max(gain.checked_add(3)? / 4);
                        if two_bar_special {
                            bounds.price =
                                bounds.price.max(rate.checked_mul(3)?.checked_add(1)? / 2);
                        }
                        0
                    };
                    bounds.premium = bounds.premium.checked_add(slots.checked_mul(premium)?)?;
                }
                _ => {}
            }
        }
        match work::Work::new(model, state, shifts) {
            Ok(work) => bounds.work = Some(work),
            Err(reason) => bounds.work_unavailable = Some(format!("{reason:#}")),
        }
        if bounds.work.is_some() && bounds.long_bonus.is_some_and(|b| b > 0) {
            if let Some(last) = shifts.iter().rposition(|s| s.visit_at_end) {
                let paid = &shifts[..=last];
                let durations: Vec<_> = paid.iter().map(|s| s.end - s.start).collect();
                let consecutive_anchored_visits = paid.iter().all(|s| s.can_plan() && s.visit_at_end)
                    && paid.windows(2).all(|pair| pair[0].end == pair[1].start);
                bounds.long_orders = rules::trading::LongOrderBound::new(
                    model.package,
                    state,
                    start,
                    &durations,
                    stock_limit,
                    consecutive_anchored_visits,
                );
            }
        }
        Some(bounds)
    }

    fn enumerates_terminal_traders(model: &Model<'_>, node: &Node, shift: Shift) -> bool {
        shift.can_plan() && shift.visit_at_end && model.staff_limit(node) > 0
            && model.rooms.iter().filter(|room| room.kind == "TRADING")
                .all(|room| room.auto_assignment && room.seats > 0)
    }
}
