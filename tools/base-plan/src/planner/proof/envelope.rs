//! 取仓容、赤金收支与生产工时松弛的交集。
use super::*;
use std::cell::{Cell, RefCell};

fn terminal_new_premium_cash_floor(target: i64, base: i128, bonus: i128) -> Option<i64> {
    if bonus <= 0 { return None; }
    let lacking = i128::from(target).checked_sub(base)?.max(0);
    let needed = lacking.checked_add(bonus - 1)?.checked_div(bonus)?;
    i64::try_from(needed).ok()
}
/// A score tie might improve on a secondary key, so do not require
/// exceeding the incumbent. All experience receives its optimistic bound.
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

/// A feasible result is dominated by a pair in each *successful* relaxation.
/// For an exact XP value x, use the largest LMD among pairs whose XP ceiling
/// reaches x, then intersect the two LMD ceilings. This avoids assuming that
/// earned XP is a multiple of a batch (opening claims may be overcredited).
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

#[derive(Default)]
struct PairEvidence {
    work: BTreeMap<i64, i64>,
    recipe_masks: BTreeMap<usize, BTreeMap<i64, i64>>,
}

/// Largest admissible experience among all bands whose optimistic
/// weighted score can still tie. Bands which cannot tie cannot be used
/// to subsidize the required premium count on a different band.
fn highest_experience_for_primary(
    bands: &[CashBand], weights: (i128, i128), incumbent: i128, quantum: i64,
) -> Option<i64> {
    let (wl, we) = weights;
    if wl <= 0 || we <= 0 { return None; }
    let mut best = None;
    for band in bands {
        let experience = round_experience_upper(band.max_exp, quantum);
        if experience < band.min_exp { continue; }
        let score = wl.checked_mul(i128::from(band.lmd_upper))?
            .checked_add(we.checked_mul(i128::from(experience))?)?;
        if score >= incumbent { best = best.max(Some(experience)); }
    }
    best
}
fn keep_best_cash(lane: &mut BTreeMap<i64, i64>, xp: i64, lmd: i64) {
    lane.entry(xp).and_modify(|v| *v = (*v).max(lmd)).or_insert(lmd);
}


/// Necessary disjunction for a uniquely located legacy premium.
/// If earned late, it displaces at least one fresh terminal premium.
fn legacy_coupon_first_cases(required: i64, last: i64, first: i64, first_floor: i64,
    force_early: bool) -> Option<Vec<(i64, bool, bool)>>
{
    let mut cases = Vec::new();
    for early in [false, true] {
        if force_early && !early { continue; }
        for carry in [false, true] {
            let n = required.checked_sub(last)?.checked_sub(i64::from(early))?
                .checked_sub(i64::from(carry))?.max(first_floor);
            if n > first { continue; }
            if n <= 0 { return None; }
            cases.push((n, carry, early));
        }
    }
    Some(cases)
}

fn restrict_legacy_cases_to_station(cases: Vec<(i64, bool, bool)>, same_station: bool) -> Vec<(i64, bool, bool)> {
    cases.into_iter().filter(|&(_, _, early)| !early || same_station).collect()
}

/// The same whole-plan legacy/carry disjunction used for opening footprints,
/// now conditioned on the actual chosen station of the unique holder.
pub(super) fn legacy_cases_for_fixed_station(
    opening: &super::gold_requirement::OpeningPremium,
    long: &rules::trading::LongOrderBound,
    station: &str,
) -> Option<Vec<(i64, bool, bool)>> {
    let ((legacy_slot, cap, _), &last) = long.legacy_premium_terminal_cap.as_ref()
        .zip(long.full_orders.get(1))?;
    if *cap >= last { return None; }
    let required = opening.legacy_coupon_floor?;
    let first = *long.full_orders.first()?;
    Some(restrict_legacy_cases_to_station(legacy_coupon_first_cases(required, last, first,
        opening.first_new_required, opening.must_earn_legacy_first)?, legacy_slot == station))
}

fn period_whole_premiums_needed(
    goal: i64, current: i64, bars: i64, price: i64, bonus: i64, active: i64, first: i64, other: i128,
) -> Option<i64> {
    if bars < 0 || price <= 0 || bonus <= 0 || first <= 0 || active < first || other < 0 { return None; }
    let without_first = i128::from(current) + i128::from(bars) * i128::from(price)
        + other + i128::from(active - first) * i128::from(bonus);
    let missing = i128::from(goal) - without_first;
    if missing <= 0 { return None; }
    i64::try_from((missing + i128::from(bonus) - 1) / i128::from(bonus)).ok()
}


fn remaining_gold_stock_upper(whole: Option<i64>, spent: Option<i64>, terminal: i64) -> i64 {
    whole.zip(spent).filter(|&(all, used)| all >= 0 && used >= 0 && used <= all)
        .and_then(|(all, used)| all.checked_sub(used)).map_or(terminal, |left| terminal.min(left))
}

fn exact_paid_gold(node: &Node) -> Option<i64> {
    node.steps.iter().try_fold(0_i64, |paid, step| {
        step.details.as_ref()?.deliver_at_end.iter().try_fold(paid, |paid, order| {
            let bars = order["goldBars"].as_i64()?;
            if bars < 0 { return None; }
            paid.checked_add(bars)
        })
    })
}

/// Room-stock payouts and materialized pending locks are visible at the
/// terminal opening. A clock without an order and the outgoing holder
/// allowance remain unknown and receive the maximum new-order bonus.
fn terminal_old_surplus_upper(
    count: i64, known: Option<(i64, i128)>, bonus: i128, imported: i64,
) -> Option<i128> {
    let previous = i128::from(count).checked_mul(bonus)?.checked_add(i128::from(imported.max(0)))?;
    let exact = known.and_then(|(visible, surplus)| {
        if visible < 0 || surplus < 0 { return None; }
        let unknown = count.checked_sub(visible)?;
        if unknown < 0 { return None; }
        i128::from(unknown).checked_mul(bonus)?.checked_add(surplus)
    });
    Some(exact.map_or(previous, |upper| upper.min(previous)))
}

struct TerminalPremiumFloor {
    with_legacy: i64,
    outside_legacy_room: Option<(String, i64)>,
}

pub(super) struct Ceiling {
    pub(super) top: Node,
    pub(super) rank: candidates::Rank,
    pub(super) capacity: Option<Value>,
    pub(super) possible: bool,
    pub(super) station_frontier: bool,
    pub(super) product_frontier_size: Option<usize>,
    pub(super) recipe_cases: Option<work::RecipeCases>,
    pub(super) cash_bands: Option<Vec<CashBand>>,
    pub(super) qualified_gold_upper: i64,
    pub(super) opening_trade_premium_reduction: i64,
    pub(super) terminal_trade_premium_reduction: i64,
}

impl Envelope {
    /// Net experience is measured from the imported inventory, not from
    /// zero. Gold deliveries only spend Gold and pay LMD. With no drones,
    /// Orundum or reserved manufacture material, the active recipes'
    /// complete batches are the only experience-item movements.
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
        if opts.orundum.is_some() || opts.max_drones > 0 || opts.drain_natural_drones {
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
        let rate = model.tick.trading.gold_rate;
        // 放宽等级条件覆盖已解锁的所有档位。没有零交付技能时，可直接给每根赤金定价。
        let mut free_orders = false;
        let mut two_bar_special = false;
        for key in state.object_keys(&["troop", "chars"])? {
            let id = state.get_str(&["troop", "chars", &key, "charId"])?;
            let phase = state
                .get_i64(&["troop", "chars", &key, "evolvePhase"])
                .unwrap_or(0);
            for b in rules::building_skills::active_buffs(
                model.package,
                &id,
                i64::MAX,
                phase,
                "TRADING",
                false,
            ) {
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
                && rate >= rules::trading::DEFAULT_GOLD_RATE)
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
                    let capacity = room["capacity"].as_i64().unwrap_or(0);
                    let extra = factory.entry(r.seats).or_insert_with(|| {
                        rules::room_speed::manufacture_capacity_bonus_bound(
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
                                let bonus =
                                    bonus.max(room["buff"]["capacity"].as_i64().unwrap_or(0));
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
                                model.tick.trading,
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
                    let premium = if rate < rules::trading::DEFAULT_GOLD_RATE {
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



    /// Exclude realizing every coupon without assuming anything about
    /// manufacturing or support assignments. Keep the raw per-period
    /// counts for phase/carry deductions and intersect only numeric budgets.
    pub(super) fn certify_role_free_root_premium_upper(
        &self, model: &Model<'_>, opening: &Node, shifts: &[Shift], pool: &[i64],
        deadline: Option<std::time::Instant>,
    ) {
        if super::expired(deadline) || self.tried_role_free_root_premium_upper.replace(true) { return; }
        let local = std::time::Instant::now().checked_add(std::time::Duration::from_secs(4));
        let deadline = deadline.into_iter().chain(local).min();
        let cap = (|| {
            let [first, last] = shifts else { return None; };
            if !first.can_plan() || !last.can_plan() || !first.visit_at_end || !last.visit_at_end
                || first.end != last.start || model.options.max_drones != 0
                || model.options.drain_natural_drones || model.options.orundum.is_some()
                || model.staff_limit(opening) == 0 || opening.steps.iter().next().is_some()
            { return None; }
            let long = self.long_orders.as_ref()?;
            long.first_synchronized_ids?;
            let (slot, deferred, _) = long.legacy_premium_terminal_cap.as_ref()?;
            let &[full_first, full_last] = long.full_orders.as_slice() else { return None; };
            if full_first <= 0 || *deferred >= full_last
                || long.max_orders != full_first.checked_add(full_last)?.checked_add(2)?
                || pool.binary_search(&long.holder).is_err()
            { return None; }
            let mut state = opening.state.fork();
            let sites = model.rooms.iter().filter(|r| r.kind == "TRADING").collect::<Vec<_>>();
            if sites.len() != state.object_len(&["building", "rooms", "TRADING"])?
                || sites.iter().any(|r| !r.auto_assignment)
            { return None; }
            let allowed = |id| pool.binary_search(&id).is_ok();
            let mut clock = long.crew_order_clock_after_paying_premiums(
                &mut state, first.start, first.end.checked_sub(first.start)?, full_first,
                None, allowed,
            )?;
            long.require_legacy_premium_mode(&mut clock);
            let catalog = long.crew_seat_catalog(&clock, &mut state, slot)?;
            let compatible = long.opening_trade_factory_footprints(
                &clock, slot, &catalog, full_first, true, None, || super::expired(deadline),
                allowed, |_| false,
            )?;
            compatible.is_empty().then(|| long.max_orders.checked_sub(1)).flatten()
        })();
        self.role_free_root_premium_upper.set(cap);
    }

    /// A hard cash target can require *new* premiums in each visit.
    /// This does not assume that any manufacturing or control role was
    /// forced. All imported and transition credits, and all admissible
    /// later premiums, are granted before requiring work from the holder.
    pub(super) fn independent_visit_premiums(
        &self, model: &Model<'_>, opening: &Node, shifts: &[Shift], pool: &[i64], maximum_gold: i64,
        deadline: Option<std::time::Instant>,
    ) -> Option<super::gold_requirement::OpeningPremium> {
        let [first, second] = shifts else { return None; };
        let goal = model.options.min_lmd;
        if goal <= 0 || first.end != second.start || !first.can_plan() || !second.can_plan()
            || !first.visit_at_end || !second.visit_at_end || model.staff_limit(opening) == 0 {
            return None;
        }
        let long = self.long_orders.as_ref()?;
        // No near-due room or zero-time lock may mint a fresh premium
        // before the full opening staffing change has taken effect.
        long.first_synchronized_ids?;
        let price = model.tick.trading.gold_rate;
        let bonus = self.long_bonus?;
        let first_full = *long.full_orders.first()?;
        let reserve = model.reserve.max(model.options.end_gold_reserve.unwrap_or(0));
        let bars = maximum_gold.checked_sub(reserve)?.max(0);
        let other_order_credit = i128::from(self.imported_premium) + 2 * i128::from(self.premium);
        let need = period_whole_premiums_needed(goal, opening.lmd, bars, price, bonus,
            long.max_orders, first_full, other_order_credit).unwrap_or(0);
        let final_full = *long.full_orders.get(1)?;
        let final_new_required = period_whole_premiums_needed(goal, opening.lmd, bars, price, bonus,
            long.max_orders, final_full, other_order_credit);
        let without_boundary_credit = i128::from(opening.lmd)
            .checked_add(i128::from(bars).checked_mul(i128::from(price))?)?
            .checked_add(other_order_credit)?
            .checked_add(i128::from(long.max_orders.checked_sub(1)?).checked_mul(i128::from(bonus))?)?;
        let requires_fresh_boundary_lock = first_full > 0 && need == first_full
            && final_new_required == Some(final_full) && i128::from(goal) > without_boundary_credit;
        if need == 0 && final_new_required.is_none() { return None; }
        if pool.binary_search(&long.holder).is_err() { return None; }
        let mut state = opening.state.fork();
        let sites = model.rooms.iter().filter(|r| r.kind == "TRADING").collect::<Vec<_>>();
        if sites.len() != state.object_len(&["building","rooms","TRADING"])? || sites.iter().any(|r| !r.auto_assignment) {
            return None;
        }
        // When old partial jobs are still intact at the exact first
        // anchor, a full new order cannot have been completed by a crew
        // that is displaced at this same timestamp.
        super::trade_opening::TradeOpening::capture(&mut state, long.holder, need.max(1), *first)?;
        let seconds = first.end.checked_sub(first.start)?;
        long.crew_order_clock(&mut state, first.start, seconds)?;
        let allowed = |id| pool.binary_search(&id).is_ok();
        let mut boundary_clock = if requires_fresh_boundary_lock && !super::expired(deadline) {
            // The one extra credit may lock at the boundary with zero
            // work, on the outgoing station even if the holder moves.
            // Grant that event freely; require only a fresh eligible ID
            // in time. The full first orders consumed the old current ID.
            long.crew_order_clock_after_paying_premiums(
                &mut state, first.start, seconds, need, None, allowed)
        } else { None };
        let force_legacy_here = (requires_fresh_boundary_lock && model.options.max_drones == 0
            && !model.options.drain_natural_drones && model.options.orundum.is_none())
            .then(|| long.legacy_premium_terminal_cap.as_ref()).flatten()
            .filter(|(_, cap, _)| *cap < final_full).map(|(slot, _, _)| slot.as_str());
        if force_legacy_here.is_some() {
            if let Some(clock) = boundary_clock.as_mut() { long.require_legacy_premium_mode(clock); }
        }
        let mut permitted = BTreeSet::new();
        if need > 0 && need <= first_full {
            for site in sites {
                if force_legacy_here.is_some_and(|slot| slot != site.id) { continue; }
                if long.new_in_station(&mut state, &site.id, first.start, seconds).is_some_and(|cap| cap < need) {
                    continue;
                }
                let boundary = boundary_clock.as_ref().filter(|_| !super::expired(deadline))
                    .and_then(|clock| {
                        let catalog = long.crew_seat_catalog(clock, &mut state, &site.id)?;
                        long.opening_trade_factory_footprints(clock, &site.id, &catalog,
                            need, true, None, || super::expired(deadline), allowed, |_| false)
                    });
                if boundary.is_none_or(|rows| !rows.is_empty()) {
                    permitted.insert(site.id.clone());
                }
            }
        }
        Some(super::gold_requirement::OpeningPremium {
            holder: long.holder,
            stations: permitted,
            cannot_keep_second: BTreeSet::new(),
            first_new_required: need,
            final_new_required,
            requires_fresh_boundary_lock,
            must_earn_legacy_first: force_legacy_here.is_some(),
            legacy_coupon_floor: None,
            busy_manufacturers: BTreeSet::new(),
        })
    }

    pub(super) fn gold_opening_requirement(
        &self, model: &Model<'_>, opening: &Node, shifts: &[Shift], pool: &[i64],
    ) -> Option<super::gold_requirement::GoldRequirement> {
        if model.options.min_lmd <= 0 || self.price <= 0 || model.staff_limit(opening) == 0
            || model.rooms.iter().filter(|r| r.kind == "CONTROL" && r.auto_assignment).count() != 1
            || model.rooms.iter().any(|r| r.kind == "MANUFACTURE" && (!r.auto_assignment || r.seats != 3))
        {
            return None;
        }
        let work = self.work.as_ref()?;
        let profile = work.speed.opening_gold_crews.as_ref()?;
        let long = self.long_orders.as_ref()?;
        let long_bonus = i128::from(self.long_bonus?);
        let premium = i128::from(self.imported_premium) + i128::from(self.premium) * (shifts.len() as i128)
            + i128::from(long.max_orders) * long_bonus;
        let shortfall = i128::from(model.options.min_lmd) - i128::from(opening.lmd) - premium;
        if shortfall <= 0 { return None; }
        // With supported fixed gold orders, new ordinary orders pay the
        // content-pack unit price. Imported surplus and long premiums are
        // already charged above. self.price is the looser fallback price
        // used when order classes cannot be separated.
        let price = i128::from(model.tick.trading.gold_rate);
        if price <= 0 { return None; }
        let spend = (shortfall + price - 1) / price;
        let mut state = opening.state.fork();
        let mut ready = 0_i128;
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            let id = current_formula(&mut state, &room.id)?;
            let formula = model.formulas.get(&id)?;
            if formula.item_id == GOLD_BAR {
                let n = state.get_i64(&["building", "rooms", "MANUFACTURE", &room.id, "outputSolutionCnt"])
                    .unwrap_or(0).max(0);
                ready = ready.checked_add(i128::from(n) * i128::from(formula.count.max(0)))?;
            }
        }
        let keep = model.reserve.max(model.options.end_gold_reserve.unwrap_or(0));
        let needed = i64::try_from(spend + i128::from(keep) - i128::from(opening.bars) - ready).ok()?;
        let (rate, total_new_gold, production) = work.gold_opening_min_rate(model, &mut state, shifts, needed)?;
        let mut required = if let Some(mut roles) = super::gold_requirement::necessary(profile, pool, rate) {
            roles.production = Some(production);
            roles
        } else {
            let all_gold = (1_usize << production.rooms.len()) - 1;
            let history = work.history_after_recipe_prefix(model, &mut state, shifts[0].start, all_gold)
                .and_then(|rates| <[i64; 3]>::try_from(rates).ok())
                .map(|rates| rates.map(|value| value.min(profile.prior_peak)))
                .unwrap_or([profile.prior_peak; 3]);
            super::gold_requirement::necessary_from_joint_batches(profile, pool, rate, production, history)?
        };
        let factory_prefix: [Vec<i64>; 3] = Default::default();
        if !required.factory_prefixes_can_pack(&factory_prefix) {
            required.production_impossible = true;
            return Some(required);
        }
        // Grant every gold bar and every possible premium of a source
        // other than the first-visit holder crew. If that is not enough,
        // that crew must itself produce the remaining new premiums.
        // Already locked, imported, and transition locks stay charged.
        let first_full = long.full_orders.first().copied().unwrap_or(0);
        let all_trade_auto = model.rooms.iter().filter(|r| r.kind == "TRADING")
            .all(|r| r.auto_assignment);
        let max_spend = (i128::from(opening.bars) + ready + i128::from(total_new_gold) - i128::from(keep)).max(0);
        // Expose the independent aggregate-work diagnostic before trusting
        // this relaxation to trim any real certificate.
        let paid_trade_work = (|| -> std::result::Result<_, &'static str> {
            if !all_trade_auto || model.options.orundum.is_some() || model.options.max_drones != 0
                || model.options.drain_natural_drones || shifts.iter().any(|s| !s.can_plan() || !s.visit_at_end)
            { return Err("unsupported-actions"); }
            let durations = shifts.iter().map(|s| s.end.checked_sub(s.start)).collect::<Option<Vec<_>>>()
                .ok_or("invalid-visit-duration")?;
            let mut old = Vec::new();
            let mut unlocked = 0;
            for room in model.rooms.iter().filter(|r| r.kind == "TRADING") {
                let id = room.id.as_str();
                let current = state.get(&["building", "rooms", "TRADING", id]).ok_or("missing-room")?;
                if current["strategy"].as_str() != Some("O_GOLD") { return Err("non-gold-trade"); }
                for order in current["stock"].as_array().ok_or("missing-stock")? {
                    // Model::gold_orders cannot sell old non-gold stock.
                    let Some(parsed) = gold_order(id, order) else { continue; };
                    old.push([parsed.cost, parsed.lmd, 0]);
                }
                let pending = dtnext_rules_core::ext::ext_get(&mut state, &["building", "pendingTrade", id]);
                if let Some(order) = pending {
                    let parsed = gold_order(id, &order).ok_or("unsupported-locked-trade")?;
                    if current["next"]["order"].as_i64() != Some(parsed.id) { return Err("unmatched-locked-trade"); }
                    // Historical locks are once-only and paid inventory is
                    // still required. This relaxed lane charges zero work.
                    old.push([parsed.cost, parsed.lmd, 0]);
                } else {
                    unlocked += 1;
                }
            }
            let target = model.options.min_lmd.checked_sub(opening.lmd).ok_or("invalid-pay-target")?;
            let gold = i64::try_from(max_spend).map_err(|_| "invalid-gold-budget")?;
            let low = long.paid_trade_work_lower_bound(*model.tick.trading, gold, target, &old, unlocked)
                .ok_or("unsupported-paid-state-space")?;
            let high = long.total_trade_work_upper_bound(&durations).and_then(|v| i64::try_from(v).ok())
                .ok_or("unproven-trade-work-capacity")?;
            Ok([low, high])
        })();
        match paid_trade_work {
            Ok([i64::MAX, _]) => required.paid_trade_work_unavailable = Some("relaxed-orders-insufficient"),
            Ok(pair) => required.paid_trade_work = Some(pair),
            Err(reason) => required.paid_trade_work_unavailable = Some(reason),
        }
        let remaining_cash = i128::from(model.options.min_lmd) - (
            i128::from(opening.lmd) + max_spend * price + premium - i128::from(first_full) * long_bonus);
        if long_bonus > 0 && first_full > 0 && remaining_cash > 0 && all_trade_auto {
            let covers = (remaining_cash + long_bonus - 1) / long_bonus;
            let first = &shifts[0];
            let duration = first.end.checked_sub(first.start)?;
            let mut manufacturers = required.indispensable_workers();
            if required.min_hunters == required.hunters.len() {
                manufacturers.extend(required.hunters.iter().copied());
            }
            let permits_trade = |id: &i64| *id != required.controller && !manufacturers.contains(id);
            let holder_can_trade = permits_trade(&long.holder);
            let possible_center = pool.iter().copied().filter(|id| *id != long.holder && !manufacturers.contains(id)).collect::<Vec<_>>();
            let center_base = model.rooms.iter().find(|r| r.kind == "CONTROL" && r.auto_assignment)
                .and_then(|_| rules::room_speed::trade_opening_base_with_required_center(
                    model.package, &mut state, &possible_center, required.controller));
            let synthetic = long.strongest_relaxed_holder_crew(pool.iter().copied().filter(|id| permits_trade(id)));
            let clock = long.crew_order_clock(&mut state, first.start, duration);
            let needed_premiums = i64::try_from(covers).ok()?;
            // If every premium allowance is essential and the one legacy
            // premium cannot coexist with all full terminal premiums, its
            // holder must already work at that legacy station in visit one.
            // This concerns the crew that earns the bonus, not when that
            // order is paid: a first-generated order can be sold later.
            // A legacy clock surviving until visit two prevents that room
            // from increasing its stock before the boundary, as captured by
            // legacy_premium_terminal_cap independently of the lineup.
            let anchored_legacy = model.options.max_drones == 0 && !model.options.drain_natural_drones
                && model.options.orundum.is_none() && long.first_synchronized_ids.is_some()
                && long.legacy_premium_terminal_cap.is_some();
            let all_premiums_required = anchored_legacy && covers == i128::from(first_full)
                && i128::from(model.options.min_lmd)
                    > i128::from(opening.lmd) + max_spend * price + premium - long_bonus;
            let legacy_coupon_floor = anchored_legacy.then(|| {
                let other_credit = i128::from(self.imported_premium)
                    + i128::from(self.premium) * (shifts.len() as i128);
                let need = i128::from(model.options.min_lmd)
                    - i128::from(opening.lmd) - max_spend * price - other_credit;
                i64::try_from((need.max(0) + long_bonus - 1) / long_bonus).ok()
            }).flatten();
            let force_legacy_here = all_premiums_required.then(|| long.legacy_premium_terminal_cap.as_ref()).flatten()
                .filter(|(_, cap, _)| long.full_orders.get(1).is_some_and(|final_full| cap < final_full))
                .map(|(slot, _, _)| slot.as_str());
            let mut stations = BTreeSet::new();
            for room in model.rooms.iter().filter(|r| r.kind == "TRADING") {
                if force_legacy_here.is_some_and(|slot| slot != room.id) { continue; }
                let queues_fit = long.new_in_station(&mut state, &room.id, first.start, duration)
                    .is_none_or(|n| i128::from(n) >= covers);
                let crew_fits = synthetic.as_ref().is_none_or(|chosen| {
                    let start = state.get_i64(&["building", "rooms", "TRADING", &room.id, "lastUpdateTime"]);
                    let old = state.get_f64(&["building", "rooms", "TRADING", &room.id, "buff", "speed"]);
                    if start.is_none_or(|time| time < first.start) { return true; }
                    let prior = room_ids(&mut state, &room.id);
                    let incoming = long.required_locked_opening_work(&mut state, &room.id, first.start);
                    old.and_then(|speed| long.crew_new_long_cap_after_incoming(&prior, chosen, speed, duration, incoming))
                        .is_none_or(|n| i128::from(n) >= covers)
                });
                let warmup_fits = !holder_can_trade || !queues_fit || !crew_fits || clock.as_ref().is_none_or(|clock| {
                    let permitted = |id| permits_trade(&id) && pool.binary_search(&id).is_ok();
                    center_base.and_then(|base| long.station_new_premiums_with_required_center(
                        clock, &mut state, &room.id, needed_premiums, permitted, base))
                        .or_else(|| long.possible_station_new_premiums(clock, &mut state, &room.id, needed_premiums, permitted))
                        .is_none_or(|count| count >= needed_premiums)
                });
                if holder_can_trade && queues_fit && crew_fits && warmup_fits { stations.insert(room.id.clone()); }
            }
            // Equality to the first period's maximum requires every
            // individually allowed premium, including the transition carry.
            // Same station then has to pay the entire work of the carry too.
            let second = &shifts[1];
            let durations = [first.end - first.start, second.end - second.start];
            let cannot_keep_second = if covers == i128::from(first_full) {
                stations.iter().filter(|id| {
                    long.cannot_keep_first_premium_station(&mut state, id, first.start, durations)
                }).cloned().collect()
            } else { BTreeSet::new() };
            required.first_premium = Some(super::gold_requirement::OpeningPremium {
                holder: long.holder, stations, cannot_keep_second,
                first_new_required: i64::try_from(covers).ok()?,
                requires_fresh_boundary_lock: covers == i128::from(first_full) && long.first_synchronized_ids.is_some(),
                must_earn_legacy_first: force_legacy_here.is_some(),
                legacy_coupon_floor,
                busy_manufacturers: manufacturers,
                // If losing even one first-visit premium misses the target, losing
                // an equally priced second-visit full premium misses it too.
                final_new_required: (covers == i128::from(first_full))
                    .then(|| long.full_orders.get(1).copied()).flatten().filter(|n| *n > 0),
            });
        }
        Some(required)
    }

    /// Find the opening Trade footprints that still leave a joint
    /// feasible Gold packing. Unlike checking a single fixed factory,
    /// every room on both sides can be addressed simultaneously here.
    pub(super) fn joint_first_trade_factory_footprints(
        &self, model: &Model<'_>, node: &Node, shifts: &[Shift], pool: &[i64],
        gold: &super::gold_requirement::GoldRequirement,
        deadline: Option<std::time::Instant>,
    ) -> Option<Vec<Vec<i64>>> {
        let [shift, terminal] = shifts else { return None; };
        if shift.end != terminal.start { return None; }
        let roles = gold.station_roles.as_ref()?;
        let opening = gold.first_premium.as_ref()?;
        let long = self.long_orders.as_ref()?;
        if !shift.can_plan() || !shift.visit_at_end || !long.trade_candidates_known(pool) { return None; }
        let mut state = node.state.fork();
        let force_carry = opening.requires_fresh_boundary_lock
            || (opening.final_new_required.is_some()
                && long.last_whole_work_cannot_replace_carry(terminal.end.checked_sub(terminal.start)?));
        let mut required_makers = gold.indispensable_workers();
        if gold.min_hunters == gold.hunters.len() { required_makers.extend(&gold.hunters); }
        let center_candidates = pool.iter().copied().filter(|id| *id != opening.holder && !required_makers.contains(id))
            .collect::<Vec<_>>();
        let control_base = rules::room_speed::trade_opening_base_with_required_center(
            model.package, &mut state, &center_candidates, gold.controller);
        let trade_free = |id| id != gold.controller && !required_makers.contains(&id);
        let relevant = roles.values().flat_map(|ids| ids.iter().copied()).collect::<BTreeSet<_>>();
        let mut possible = BTreeSet::new();
        let legacy = long.legacy_premium_terminal_cap.as_ref()
            .zip(long.full_orders.get(1)).filter(|((_, cap, _), last)| cap < *last);
        let mut disjunction = Vec::new();
        if let Some((required, ((legacy_slot, _, _), &last))) = opening.legacy_coupon_floor.zip(legacy) {
            let first = *long.full_orders.first()?;
            // Without earning the legacy premium in visit one, the last
            // visit can earn either all its fresh premiums OR its legacy
            // premium plus at most one fewer fresh one. Earning it early
            // gains a separate credit, but requires that station and mode.
            disjunction.extend(legacy_coupon_first_cases(required, last, first,
                opening.first_new_required, opening.must_earn_legacy_first)?
                .into_iter().map(|(n, carry, early)| (n, carry, early.then_some(legacy_slot.as_str()))));
        } else {
            let early = long.legacy_premium_terminal_cap.as_ref()
                .filter(|_| opening.must_earn_legacy_first).map(|(slot, _, _)| slot.as_str());
            disjunction.push((opening.first_new_required, force_carry, early));
        }
        for (need, carry, early_slot) in disjunction {
            if super::expired(deadline) { return None; }
            let mut clock = long.crew_order_clock_after_paying_premiums(
                &mut state, shift.start, shift.end.checked_sub(shift.start)?, need,
                control_base, trade_free)?;
            if early_slot.is_some() { long.require_legacy_premium_mode(&mut clock); }
            for slot in &opening.stations {
                if early_slot.is_some_and(|only| only != slot) { continue; }
                if super::expired(deadline) { return None; }
                let catalog = long.crew_seat_catalog(&clock, &mut state, slot)?;
                possible.extend(long.opening_trade_factory_footprints(&clock, slot, &catalog, need,
                    carry, control_base, || super::expired(deadline),
                    |id| trade_free(id) && pool.binary_search(&id).is_ok(),
                    |id| relevant.contains(&id))?);
                if possible.contains(&vec![]) { return Some(vec![vec![]]); }
            }
        }
        let mut result = Vec::<Vec<i64>>::new();
        let mut memo = BTreeMap::new();
        let empty: [Vec<i64>; 3] = Default::default();
        let mut possible = possible.into_iter().collect::<Vec<_>>();
        possible.sort_unstable_by_key(Vec::len);
        for reserved in possible {
            // A strictly smaller feasible footprint relaxes every Gold
            // prefix the larger footprint could satisfy. This does not
            // choose a replacement for any actual Trade actions.
            if result.iter().any(|known| known.iter().all(|id| reserved.contains(id))) { continue; }
            if super::expired(deadline) { return None; }
            let feasible = gold.packing_key_excluding(&empty, &reserved).is_none_or(|key| {
                *memo.entry(key.clone()).or_insert_with(|| gold.packing_can_finish(&key))
            });
            if feasible { result.push(reserved); }
        }
        Some(result)
    }
    fn enumerates_terminal_traders(model: &Model<'_>, node: &Node, shift: Shift) -> bool {
        shift.can_plan() && shift.visit_at_end && model.staff_limit(node) > 0
            && model.rooms.iter().filter(|room| room.kind == "TRADING")
                .all(|room| room.auto_assignment && room.seats > 0)
    }
    pub(super) fn required_final_premium_stations(
        &self, model: &Model<'_>, opening: &super::gold_requirement::OpeningPremium,
        node: &mut Node, shift: Shift, pool: &[i64],
    ) -> Option<(i64, i64, BTreeSet<String>)> {
        let long = self.long_orders.as_ref()?;
        if !Self::enumerates_terminal_traders(model, node, shift) { return None; }
        let floor = self.terminal_cash_requires_new_premiums(model, node, shift, model.options.min_lmd, None);
        let need = opening.final_new_required.into_iter()
            .chain(floor.as_ref().map(|f| f.with_legacy)).max().filter(|&n| n > 0)?;
        let state = &mut node.state;
        let ban = opening.repeat_ban(state).map(|(_, id)| id);
        self.final_premium_stations_for_count(model, state, shift, pool, long, need, ban.as_deref(), floor.and_then(|f| f.outside_legacy_room))
    }


    pub(super) fn final_premiums_from_real_cash_and_gold(
        &self, model: &Model<'_>, node: &mut Node, shift: Shift, pool: &[i64],
        terminal_bars: i64, root_bars: Option<i64>, already_required: i64,
    ) -> Option<(i64, i64, BTreeSet<String>)> {
        if model.options.min_lmd <= 0 || !Self::enumerates_terminal_traders(model, node, shift) {
            return None;
        }
        let long = self.long_orders.as_ref()?;
        // A delivery receipt says how many bars were actually spent, not
        // the nominal price of a candidate order. Missing details merely
        // leave the independent terminal production ceiling unchanged.
        let gold = remaining_gold_stock_upper(root_bars, exact_paid_gold(node), terminal_bars);
        let floor = self.terminal_cash_requires_new_premiums(model, node, shift, model.options.min_lmd, Some(gold))?;
        if floor.with_legacy <= 0 || (floor.with_legacy <= already_required
            && floor.outside_legacy_room.as_ref().is_none_or(|(_, outside)| *outside <= already_required))
        { return None; }
        self.final_premium_stations_for_count(model, &mut node.state, shift, pool, long,
            floor.with_legacy.max(already_required), None, floor.outside_legacy_room)
    }

    /// Applies to unconstrained optimization too, not just a hard cash
    /// floor. This only adds a necessary condition that can preserve a tie.
    pub(super) fn final_premium_stations_for_score(
        &self, model: &Model<'_>, node: &mut Node, shift: Shift, pool: &[i64],
        ceiling: &Ceiling, incumbent: candidates::Rank,
    ) -> Option<(i64, i64, BTreeSet<String>)> {
        if !Self::enumerates_terminal_traders(model, node, shift) { return None; }
        let long = self.long_orders.as_ref()?;
        let experience_upper = ceiling.cash_bands.as_deref().and_then(|bands| {
            highest_experience_for_primary(bands, self.weights, incumbent.0, self.experience_quantum(model))
        }).map_or(ceiling.top.exp, |xp| xp.min(ceiling.top.exp));
        let wants = cash_floor_for_primary_tie(incumbent.0, experience_upper, self.weights)?;
        if wants <= model.options.min_lmd { return None; }
        let floor = self.terminal_cash_requires_new_premiums(model, node, shift, wants, Some(ceiling.qualified_gold_upper))?;
        if floor.with_legacy <= 0 { return None; }
        self.final_premium_stations_for_count(model, &mut node.state, shift, pool, long,
            floor.with_legacy, None, floor.outside_legacy_room)
    }

    fn final_premium_stations_for_count(
        &self, model: &Model<'_>, state: &mut PlayerState, shift: Shift, pool: &[i64],
        long: &rules::trading::LongOrderBound, need: i64, excluded_station: Option<&str>,
        outside_legacy: Option<(String, i64)>,
    ) -> Option<(i64, i64, BTreeSet<String>)> {
        let duration = shift.end.checked_sub(shift.start)?;
        let site_need = |slot: &str| outside_legacy.as_ref().filter(|(owner, _)| owner != slot)
            .map_or(need, |(_, outside)| need.max(*outside));
        let legacy_cap = outside_legacy.as_ref().and_then(|_| long.surviving_legacy_premium_room(state, shift.start, shift.end));
        let mut stations: BTreeSet<_> = model.rooms.iter().filter(|r| r.kind == "TRADING").filter(|r| {
            let want = site_need(&r.id);
            Some(r.id.as_str()) != excluded_station
                && long.full_orders.last().is_none_or(|&global| want <= global)
                && legacy_cap.is_none_or(|(slot, cap)| slot != r.id || cap >= want)
                && long.new_in_station(state, &r.id, shift.start, duration).is_none_or(|cap| cap >= want)
        }).map(|r| r.id.clone()).collect();
        if need > 0 && !stations.is_empty() {
            if let Some(clock) = long.crew_order_clock(state, shift.start, duration) {
                // Use each station's actual inherited terminal opening.
                // Unknown clocks/rate profiles must leave that site open.
                // The relaxed roles may still use the same member twice;
                // never equate two normal eligible roster identities.
                stations.retain(|slot| {
                    let want = site_need(slot);
                    long.possible_station_new_premiums(&clock, state, slot, want,
                        |id| pool.binary_search(&id).is_ok()).is_none_or(|cap| cap >= want)
                });
            }
        }
        Some((long.holder, need, stations))
    }

    /// Subtract cash already earned, then give this last visit every
    /// independently possible bar and every premium that need not be
    /// minted by its assigned holder. This can demand new premiums even
    /// when the global two-visit extremes did not require all of them.
    fn terminal_cash_requires_new_premiums(
        &self, model: &Model<'_>, node: &Node, shift: Shift, target: i64, maximum_gold: Option<i64>,
    ) -> Option<TerminalPremiumFloor> {
        let long = self.long_orders.as_ref()?;
        let bonus = i128::from(self.long_bonus?).max(0);
        let unit = i128::from(model.tick.trading.gold_rate);
        if bonus == 0 || unit <= 0 || target <= 0 { return None; }
        let mut state = node.state.fork();
        if long.full_orders.len() != 2 || rules::accrue::building_clock(&mut state) != Some(shift.start) {
            return None;
        }
        let actual = state.object_keys(&["building", "rooms", "TRADING"])?;
        let model_rooms = model.rooms.iter().filter(|room| room.kind == "TRADING").collect::<Vec<_>>();
        if model_rooms.iter().any(|room| !room.auto_assignment)
            || actual.iter().map(String::as_str).collect::<BTreeSet<_>>()
                != model_rooms.iter().map(|room| room.id.as_str()).collect::<BTreeSet<_>>()
        {
            return None;
        }
        let full = *long.full_orders.last()?;
        // With anchoring disabled the common order envelope grants the
        // full last-visit limit plus all imported/pending and prior-holder
        // opening allowances, without assuming where the holder will go.
        let (all, visible) = self.remaining_premiums(model, &mut state, &[shift], false)?;
        let old = all.checked_sub(full)?;
        if old < 0 { return None; }
        let mut gold = i128::from(node.bars);
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            let recipe = current_formula(&mut state, &room.id)?;
            let formula = model.formulas.get(&recipe)?;
            if formula.item_id == GOLD_BAR {
                let ready = state.get_i64(&["building","rooms","MANUFACTURE",&room.id,"outputSolutionCnt"])
                    .unwrap_or(0).max(0);
                gold = gold.checked_add(i128::from(ready) * i128::from(formula.count.max(0)))?;
            }
        }
        for factory in &self.factories {
            gold = gold.checked_add(i128::from(factory.limit(&mut state, 1, model.input_capacity).0))?;
        }
        let keep = model.reserve.max(model.options.end_gold_reserve.unwrap_or(0));
        let gold = maximum_gold.map_or(gold, |bound| gold.min(i128::from(bound)));
        let regular = (gold - i128::from(keep)).max(0).checked_mul(unit)?
            .checked_add(i128::from(self.premium.max(0)))?
            .checked_add(i128::from(node.lmd))?;
        let base = regular.checked_add(terminal_old_surplus_upper(old, visible, bonus, self.imported_premium)?)?;
        let with_legacy = terminal_new_premium_cash_floor(target, base, bonus)?;
        let outside_legacy_room = (|| {
            if model.options.max_drones != 0 || model.options.drain_natural_drones || model.options.orundum.is_some()
                || old <= visible.map_or(0, |(count, _)| count)
            { return None; }
            let (site, _) = long.surviving_legacy_premium_room(&mut state, shift.start, shift.end)?;
            // This source can still be earned, but only by assigning the
            // holder here. Remove its single unknown credit elsewhere.
            let outside_base = regular.checked_add(terminal_old_surplus_upper(
                old.checked_sub(1)?, visible, bonus, self.imported_premium)?)?;
            let outside = terminal_new_premium_cash_floor(target, outside_base, bonus)?;
            (outside > with_legacy).then(|| (site.to_owned(), outside))
        })();
        Some(TerminalPremiumFloor { with_legacy, outside_legacy_room })
    }

    /// An independent limit on non-base payouts at the final visit.
    /// Count current paid-order candidates by their actual amounts;
    /// grant every unknown clock and every full new premium its full
    /// allowance, without assuming a holder station or a projected speed.
    fn terminal_payout_bonus_upper(&self, model: &Model<'_>, state: &mut PlayerState, shift: Shift) -> Option<i128> {
        let long = self.long_orders.as_ref()?;
        let bonus = i128::from(self.long_bonus?);
        let unit = model.tick.trading.gold_rate;
        if bonus <= 0 || unit <= 0 || long.full_orders.len() != 2 || model.options.orundum.is_some()
            || model.options.max_drones > 0 || model.options.drain_natural_drones || !shift.visit_at_end
            || !rules::trading::fixed_orders_enabled(state)
            || rules::accrue::building_clock(state) != Some(shift.start) { return None; }
        let actual = state.object_keys(&["building","rooms","TRADING"])?;
        let modeled = model.rooms.iter().filter(|r| r.kind == "TRADING").map(|r| r.id.as_str()).collect::<BTreeSet<_>>();
        if actual.iter().map(String::as_str).collect::<BTreeSet<_>>() != modeled
            || actual.iter().any(|slot| state.get_str(&["building","rooms","TRADING",slot,"strategy"]).as_deref() != Some("O_GOLD"))
        { return None; }
        let full = *long.full_orders.last()?;
        let (all, visible) = self.remaining_premiums(model, state, &[shift], false)?;
        let old = all.checked_sub(full)?;
        if old < 0 || full < 0 || visible.is_none() { return None; }
        i128::from(full).checked_mul(bonus)?
            .checked_add(terminal_old_surplus_upper(old, visible, bonus, self.imported_premium)?)?
            .checked_add(i128::from(self.premium.max(0)))
    }

    pub(super) fn tighten_terminal_cash_after_receipts(
        &self, model: &Model<'_>, node: &Node, shift: Shift, root: &Ceiling, terminal: &mut Ceiling,
    ) -> Option<i64> {
        // This is the genuine second frame of the same two-visit hard
        // problem. Never use a projected candidate's receipts or a
        // tighter rank-conditional root stock as an inventory supply.
        if node.steps.iter().take(2).count() != 1 { return None; }
        let Some(paid) = exact_paid_gold(node) else { return None; };
        let Some(left) = root.qualified_gold_upper.checked_sub(paid).filter(|&v| v >= 0) else { return None; };
        let spendable = left.min(terminal.qualified_gold_upper)
            .saturating_sub(model.reserve.max(model.options.end_gold_reserve.unwrap_or(0))).max(0);
        let Some(extra) = self.terminal_payout_bonus_upper(model, &mut node.state.fork(), shift) else { return None; };
        let projected = i128::from(spendable).checked_mul(i128::from(model.tick.trading.gold_rate))
            .and_then(|base| base.checked_add(extra))
            .and_then(|total| total.checked_add(i128::from(node.lmd)))
            .and_then(|cap| i64::try_from(cap).ok());
        let Some(cap) = projected.filter(|&v| v < terminal.top.lmd) else { return None; };
        let decrease = terminal.top.lmd.saturating_sub(cap);
        terminal.top.lmd = cap;
        terminal.rank = terminal.rank.min(model.rank(&terminal.top, true));
        if let Some(bands) = terminal.cash_bands.as_mut() {
            for band in bands { band.lmd_upper = band.lmd_upper.min(cap); }
        }
        Some(decrease)
    }

    /// A complete production prefix also fixes every TRADE destination.
    /// A later support write can remove its workers but cannot add new
    /// workers to it. Grant both the old and the selected full crew, the
    /// raw stored speed, and arbitrary support. A moved holder can appear
    /// in more than one optimistic roster, so take a maximum, not the
    /// site which happened to appear last.
    fn fixed_opening_trade_premiums(
        &self, model: &Model<'_>, state: &mut PlayerState, shift: Shift, actions: &[Action],
    ) -> Option<i64> {
        let bound = self.long_orders.as_ref()?;
        bound.first_synchronized_ids?;
        if model.options.max_drones > 0 || model.options.drain_natural_drones || model.options.orundum.is_some() {
            return None;
        }
        super::trade_opening::TradeOpening::capture(state, bound.holder, 1, shift)?;
        let actual = state.object_keys(&["building","rooms","TRADING"])?;
        let sites = model.rooms.iter().filter(|r| r.kind == "TRADING").collect::<Vec<_>>();
        if sites.iter().any(|r| !r.auto_assignment) || actual.iter().map(String::as_str).collect::<BTreeSet<_>>()
            != sites.iter().map(|r| r.id.as_str()).collect::<BTreeSet<_>>() { return None; }
        let duration = shift.end.checked_sub(shift.start)?;
        let mut best = 0;
        for site in sites {
            let prior = room_ids(state, &site.id);
            let desired = actions.iter().find_map(|action| match action {
                Action::Assign(room, crew) if room == &site.id => Some(crew.as_slice()),
                _ => None,
            }).unwrap_or(&prior);
            if !desired.contains(&bound.holder) { continue; }
            let old = state.get_f64(&["building","rooms","TRADING",&site.id,"buff","speed"])?;
            let work = bound.required_locked_opening_work(state, &site.id, shift.start);
            // Unknown for ANY possible holder station fails the cap open.
            best = best.max(bound.crew_new_long_cap_after_incoming(&prior, desired, old, duration, work)?);
        }
        Some(best)
    }

    fn remaining_premiums(
        &self,
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
        anchor_last_visit: bool,
    ) -> Option<(i64, Option<(i64, i128)>)> {
        let bound = self.long_orders.as_ref()?;
        let periods = shifts.iter().rposition(|s| s.visit_at_end)? + 1;
        let first = bound.full_orders.len().checked_sub(periods)?;
        if first == 0 {
            return Some((bound.max_orders, None));
        }
        // 前面班次的工时不能转移。只保留已成单、锁单和可能尚在计时的导入单。
        let full = bound.full_orders[first..].iter().sum::<i64>() + periods as i64 - 1;
        let mut existing = 0;
        let mut visible = (0_i64, 0_i128);
        let mut legacy = 0;
        let rate = model.tick.trading.gold_rate;
        // At the last visit the sole premium skill can work in only one
        // selected station. Before staffing is known allow *all* stations,
        // but independently charge each station its own incoming order.
        let mut complete_trade_layout = || {
            state.object_keys(&["building", "rooms", "TRADING"]).is_some_and(|actual| {
                actual.iter().map(String::as_str).collect::<BTreeSet<_>>()
                    == model.rooms.iter().filter(|r| r.kind == "TRADING")
                        .map(|r| r.id.as_str()).collect::<BTreeSet<_>>()
            })
        };
        let mut anchored = (anchor_last_visit && periods == 1 && shifts[0].visit_at_end
            && complete_trade_layout()).then_some(0_i64);
        for r in model.rooms.iter().filter(|r| r.kind == "TRADING") {
            let room = state.get(&["building", "rooms", "TRADING", &r.id])?;
            if room["lastUpdateTime"].as_i64()? < shifts[0].start {
                return None;
            }
            if let Some(best) = anchored {
                anchored = bound.new_in_station(state, &r.id, shifts[0].start, shifts[0].end.checked_sub(shifts[0].start)?)
                    .map(|room_max| best.max(room_max));
            }
            let pending = dtnext_rules_core::ext::ext_get(state, &["building", "pendingTrade", &r.id]);
            for order in room["stock"].as_array()?.iter().chain(pending.iter()) {
                if let Some(order) = gold_order(&r.id, order) {
                    let excess = i128::from(order.lmd) - i128::from(order.cost) * i128::from(rate);
                    if excess > 0 {
                        existing += 1;
                        visible.0 += 1;
                        visible.1 = visible.1.checked_add(excess)?;
                    }
                }
            }
            let next = &room["next"];
            if pending.is_none() && next["processPoint"].as_f64()? < next["maxPoint"].as_f64()? {
                legacy += 1;
            }
            // Keep one transient lock unless the old holder's station
            // is provably unable to replace its positive fixed clock now.
            if room_ids(state, &r.id).contains(&bound.holder) && !(periods == 1
                && shifts[0].can_plan() && shifts[0].visit_at_end && pending.is_some()
                && rules::trading::has_blocking_opening_lock(state, &r.id, shifts[0].start))
            {
                existing += 1;
            }
        }
        let all = anchored.unwrap_or(full).min(full) + existing + legacy.min(bound.imported_clocks);
        Some((all, Some(visible)))
    }

    pub(super) fn ceiling(
        &self,
        model: &Model<'_>,
        node: &Node,
        visits: i64,
        shifts: &[Shift],
        seconds: i64,
        report: bool,
        opening_actions: Option<work::OpeningConstraint<'_>>,
    ) -> Ceiling {
        self.ceiling_against(model, node, visits, shifts, seconds, report, opening_actions, None)
    }

    pub(super) fn ceiling_against(
        &self, model: &Model<'_>, node: &Node, visits: i64, shifts: &[Shift],
        seconds: i64, report: bool, opening_actions: Option<work::OpeningConstraint<'_>>,
        comparison: Option<candidates::Rank>,
    ) -> Ceiling {
        let mut top = node.fork();
        if visits == 0 {
            return Ceiling {
                rank: model.rank(&top, true),
                qualified_gold_upper: top.bars,
                opening_trade_premium_reduction: 0,
                terminal_trade_premium_reduction: 0,
                capacity: None,
                possible: true,
                station_frontier: false,
                product_frontier_size: None,
                recipe_cases: None,
                cash_bands: None,
                top,
            };
        }
        // 已完工未领取的批次独立于剩余排产，换方和上线都可能将其收入库存。
        for r in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            if let Some(f) =
                current_formula(&mut top.state, &r.id).and_then(|k| model.formulas.get(&k))
            {
                let n = top
                    .state
                    .get_i64(&[
                        "building",
                        "rooms",
                        "MANUFACTURE",
                        &r.id,
                        "outputSolutionCnt",
                    ])
                    .unwrap_or(0)
                    .max(0)
                    .saturating_mul(f.count.max(0));
                top.exp = top.exp.saturating_add(
                    n.saturating_mul(*model.exp_items.get(&f.item_id).unwrap_or(&0)),
                );
                if f.item_id == GOLD_BAR {
                    top.bars = top.bars.saturating_add(n);
                }
            }
        }
        let keep = model
            .reserve
            .max(model.options.end_gold_reserve.unwrap_or(0));
        let rate = self.price;
        let (wl, we) = self.weights;
        let extra = self
            .premium
            .saturating_mul(visits)
            .saturating_add(self.imported_premium);
        let opening = wl
            * (i128::from(node.lmd)
                + i128::from(extra)
                + i128::from(top.bars.saturating_sub(keep)) * i128::from(rate))
            + we * i128::from(top.exp);
        let mut joint = opening;
        let mut exp: i64 = 0;
        let mut bars: i64 = 0;
        for production in &self.factories {
            let (gold, xp) = production.limit(&mut top.state, visits, model.input_capacity);
            // A visit can collect at most one recipe per factory. For a fixed
            // recipe this also accounts for the exact remaining queue.
            joint = joint.saturating_add(
                (wl * i128::from(gold.saturating_mul(rate))).max(we * i128::from(xp)),
            );
            exp = exp.saturating_add(xp);
            bars = bars.saturating_add(gold);
        }
        let mut lmd_limit = self.lmd.saturating_mul(visits);
        let mut order_budget = self.long_orders.as_ref().map_or(i64::MAX, |bound| {
            let remaining = self
                .remaining_premiums(model, &mut top.state, shifts, opening_actions.is_none())
                .map(|(count, _)| count)
                .unwrap_or(bound.max_orders)
                .min(bound.max_orders);
            // 导入收益另计，无法区分其来源时不扣次。没有明细的步骤同样放宽。
            if self.imported_premium != 0 {
                return remaining;
            }
            let used = node
                .steps
                .iter()
                .filter_map(|step| step.details.as_ref())
                .flat_map(|s| &s.deliver_at_end)
                .filter(|o| {
                    o["goldBars"]
                        .as_i64()
                        .zip(o["lmd"].as_i64())
                        .is_some_and(|(n, v)| v > n.saturating_mul(model.tick.trading.gold_rate))
                })
                .count();
            remaining.min((bound.max_orders - used as i64).max(0))
        });
        if visits == 2 && shifts.len() == 2 && node.steps.iter().next().is_none() {
            if let Some(cap) = self.role_free_root_premium_upper.get() {
                order_budget = order_budget.min(cap);
            }
        }
        let opening_trade_premium_reduction = (|| {
            let [first, second] = shifts else { return None; };
            if visits != 2 || node.steps.iter().next().is_some() || first.end != second.start
                || !second.visit_at_end || !second.can_plan() { return None; }
            let selection = opening_actions.filter(|c| c.fixed_traders)?;
            let long = self.long_orders.as_ref()?;
            let full = *long.full_orders.first()?;
            let chosen = self.fixed_opening_trade_premiums(model, &mut top.state, *first, selection.actions)?;
            // The product frontier shares this bound. Only replace the
            // fresh FIRST coupon; every old, boundary and later coupon
            // keeps its original allowance.
            let discount = full.saturating_sub(chosen).max(0);
            let revised = order_budget.min(long.max_orders.saturating_sub(discount));
            let reduction = order_budget.saturating_sub(revised);
            order_budget = revised;
            Some(reduction)
        })().unwrap_or(0);
        let mut terminal_trade_premium_reduction = 0;
        // A room-specific payout cap can replace one visit's capacity only
        // when this crew actually reaches that visit before another shift.
        if let Some(selection) = opening_actions.filter(|c| {
            c.fixed_traders && shifts[0].can_plan() && shifts[0].visit_at_end
                && rules::trading::production_idle_enabled(&mut top.state)
        }) {
            let actions = selection.actions;
            let opening_clock = rules::accrue::building_clock(&mut top.state);
            let mut anchored = self.long_orders.is_some();
            let mut possible_new = Some((0_i64, 0_i64));
            let mut prior_holder = false;
            let mut premium_on_hand = 0_i64;
            let holder = self.long_orders.as_ref().map(|b| b.holder);
            for (id, capacity) in &self.trade_capacity {
                let prior = room_ids(&mut top.state, id);
                let desired = actions.iter().find_map(|a| match a {
                    Action::Assign(slot, crew) if slot == id => Some(crew.as_slice()),
                    _ => None,
                }).unwrap_or(&prior);
                let vacant = desired.iter().all(|&w| w <= 0);
                let exact_vacancy = vacant && opening_clock == Some(shifts[0].start);
                let exact_lock = opening_clock == Some(shifts[0].start)
                    && rules::trading::has_blocking_opening_lock(&mut top.state, id, shifts[0].start);
                let opening_lock_blocks = visits == 1 && exact_lock;
                if let Some(person) = holder {
                    prior_holder |= prior.contains(&person) && !opening_lock_blocks;
                }
                let room = top.state.get(&["building", "rooms", "TRADING", id]);
                let stock = room.as_ref().and_then(|r| r["stock"].as_array());
                let on_time = room.as_ref().and_then(|r| r["lastUpdateTime"].as_i64()).is_some_and(|x| x >= shifts[0].start);
                let known_strategy = room.as_ref().is_some_and(|r| r["strategy"].as_str() == Some("O_GOLD"));
                if !on_time || stock.is_none() || !known_strategy { anchored = false; continue; }
                let pending = dtnext_rules_core::ext::ext_get(&mut top.state, &["building", "pendingTrade", id]);
                let valid_pending = pending.as_ref().is_none_or(|order| {
                    room.as_ref().and_then(|r| r["next"]["order"].as_i64()).zip(order["instId"].as_i64())
                        .is_some_and(|(a, b)| a >= 0 && a == b)
                });
                if !valid_pending { anchored = false; continue; }
                if visits == 1 && pending.is_none() && room.as_ref().is_some_and(|row| {
                    row["next"]["maxPoint"].as_i64().zip(row["next"]["processPoint"].as_f64())
                        .is_none_or(|(max, left)| !left.is_finite() || left < max as f64)
                }) {
                    // A legacy missing lock may earn a premium under
                    // the new roster. Keep the unanchored allowance.
                    anchored = false;
                }
                if visits == 1 && holder.is_some_and(|id| desired.contains(&id)) {
                    let site = self.long_orders.as_ref().and_then(|bound| {
                        let duration = shifts[0].end.checked_sub(shifts[0].start)?;
                        let broad = bound.new_in_station(&mut top.state, id, shifts[0].start, seconds)?;
                        let cap = if exact_lock && shifts.len() == 1 {
                            let work = bound.required_locked_opening_work(&mut top.state, id, shifts[0].start);
                            room.as_ref().and_then(|r| r["buff"]["speed"].as_f64())
                                .and_then(|old| bound.crew_new_long_cap_after_incoming(&prior, desired, old, duration, work))
                                .map_or(broad, |by_crew| broad.min(by_crew))
                        } else { broad };
                        Some((broad, cap))
                    });
                    // Unknown for a possible holder station fails open.
                    possible_new = possible_new.zip(site).map(|((a, b), (c, d))| (a.max(c), b.max(d)));
                }
                let (mut cash, mut premiums) = (0_i64, 0_i64);
                // Empty, idle-enabled rooms cannot work on a positive
                // pending order after the same-time assignment. Closing a
                // stock delivery at visit time does not add any elapsed work.
                // The root imported premium allowance is separate.
                let payable_pending = pending.as_ref().filter(|_| !(exact_vacancy && opening_lock_blocks));
                for order in stock.unwrap().iter().chain(payable_pending).filter_map(|o| gold_order(id, o)) {
                    cash = cash.saturating_add(order.lmd.max(0));
                    premiums += i64::from(order.lmd > model.tick.trading.gold_rate.saturating_mul(order.cost));
                }
                premium_on_hand = premium_on_hand.saturating_add(premiums);
                let room_capped = if vacant {
                    let not_due_at_opening = opening_clock.is_some_and(|latest| latest >= shifts[0].start)
                        && room.as_ref().and_then(|r| r["next"]["processPoint"].as_f64()).is_some_and(|p| p.is_finite() && p > 0.0);
                    // A legacy zero-point clock can complete while settling an earlier
                    // same-timestamp assignment, before this room becomes empty.
                    not_due_at_opening.then_some(cash)
                } else if let (Some(bound), Some(speed)) = (&self.long_orders, room.as_ref().and_then(|r| r["buff"]["speed"].as_f64())) {
                    let opening_lock_credited = exact_lock && payable_pending.and_then(|order| gold_order(id, order)).is_some();
                    // Credit the known lock's payout but charge the work
                    // that must precede any distinct new order.
                    let incoming = if visits == 1 && shifts.len() == 1 && opening_lock_credited
                        && model.options.max_drones == 0 && !model.options.drain_natural_drones
                        && model.options.orundum.is_none()
                    {
                        // Cushion floating-point boundary normalization.
                        bound.required_locked_opening_work(&mut top.state, id, shifts[0].start)
                            .saturating_sub(1).max(0)
                    } else { 0 };
                    bound.pending_crew_cash_ceiling(&prior, desired, speed, shifts[0].end - shifts[0].start,
                        model.tick.trading.gold_rate, opening_lock_credited, incoming)
                        .map(|from_work| from_work.saturating_add(cash))
                } else { None };
                if let Some(capped) = room_capped {
                    lmd_limit = lmd_limit.saturating_sub(capacity.saturating_sub(capped).max(0));
                }
            }
            if visits == 1 && anchored {
                if let Some(bound) = &self.long_orders {
                    if let Some((broad, fixed_crew)) = possible_new {
                        let credit = premium_on_hand.saturating_add(bound.imported_clocks)
                            .saturating_add(i64::from(prior_holder));
                        let before = order_budget.min(broad.saturating_add(credit));
                        order_budget = before.min(fixed_crew.saturating_add(credit));
                        terminal_trade_premium_reduction = before.saturating_sub(order_budget);
                    }
                }
            }
        }
        let cash = |bars: i64, batches: bool| {
            let available = bars.saturating_sub(keep).max(0);
            // 只有长单能溢价时，每领取一次加成至少需要四根。
            let gain = match self.long_bonus {
                Some(bonus) if batches => {
                    let unit = i128::from(model.tick.trading.gold_rate);
                    let bonus = i128::from(bonus);
                    let count = (available / 4).min(order_budget);
                    let mut payout = i128::from(available) * unit + i128::from(count) * bonus;
                    // 普通单最少两根。余一根时只能放弃这根，或少领一笔溢价。
                    if !self.imported_unit_orders && available - count * 4 == 1 {
                        payout -= if available == 1 {
                            unit
                        } else {
                            unit.min(bonus)
                        };
                    }
                    payout.min(i128::from(i64::MAX)) as i64
                }
                _ => available.saturating_mul(rate),
            };
            gain.saturating_add(extra)
                .min(lmd_limit)
        };
        // Unconditioned nodes are evaluated once per frame and can cache
        // these tighter recipe ranks. Do not repeat the costing per staff suffix.
        let pairs = (report || opening_actions.is_none()).then(|| RefCell::new(PairEvidence::default()));
        // Every accepted transition uses checked integer inventory credits
        // and their gcd. Round only upper allowances, never the recorded
        // output of a concrete plan.
        let quantum = self.experience_quantum(model);
        // The general work lane includes one optimistic Gold allowance for
        // every admissible XP batch count. Retain the largest gross stock
        // among pairs that can satisfy the hard floors. This separate cap
        // does not change rank or cash-band construction.
        let qualified_stock = Cell::new(None::<i64>);
        let value = |gold: i64, xp: i64, lane: work::PairLane| {
            let stock = top.bars.saturating_add(gold.min(bars));
            let lmd = top.lmd.saturating_add(cash(stock, true));
            let xp = round_experience_upper(top.exp.saturating_add(xp.min(exp)), quantum);
            if stock < keep || lmd < model.options.min_lmd || xp < model.options.min_exp {
                return None;
            }
            if matches!(lane, work::PairLane::Work) {
                qualified_stock.set(qualified_stock.get().max(Some(stock)));
            }
            if let Some(pairs) = &pairs {
                let mut pairs = pairs.borrow_mut();
                let bucket = match lane {
                    work::PairLane::Work => &mut pairs.work,
                    work::PairLane::Recipe(mask) => pairs.recipe_masks.entry(mask).or_default(),
                };
                keep_best_cash(bucket, xp, lmd);
            }
            // To tie the relaxed LMD value, a plan needs at least this much
            // gold spending. Existing-order premiums are allowed separately.
            // Binary-search the monotone relaxed cash envelope, not real orders.
            let mut least = 0;
            let mut most = stock.saturating_sub(keep);
            while least < most {
                let mid = least + (most - least) / 2;
                if top.lmd.saturating_add(cash(keep.saturating_add(mid), true)) >= lmd {
                    most = mid;
                } else {
                    least = mid + 1;
                }
            }
            Some(model.terminal_rank(
                lmd,
                xp,
                node.drones,
                node.changes,
                stock.saturating_sub(least),
            ))
        };
        let hard_target = if opening_actions.is_none() && (shifts.len() == 1 || (report && shifts.len() == 2)) &&
            (model.options.min_lmd > top.lmd || model.options.min_exp > top.exp || keep > top.bars)
        {
            let gold_ok = |extra: i64| {
                let stock = top.bars.saturating_add(extra);
                stock >= keep && top.lmd.saturating_add(cash(stock, true)) >= model.options.min_lmd
            };
            let mut last = bars.max(0);
            if gold_ok(last) {
                let mut first = 0;
                while first < last {
                    let mid = first + (last - first) / 2;
                    if gold_ok(mid) { last = mid; } else { first = mid + 1; }
                }
                Some(work::ProductionTarget {
                    gold: first,
                    experience: model.options.min_exp.saturating_sub(top.exp).max(0),
                })
            } else { None }
        } else { None };
        let mut capacity = None;
        let mut possible = true;
        let mut station_frontier = false;
        let mut product_frontier_size = None;
        let mut recipe_cases = None;
        let mut coupled_rank = None;
        let mut applied = false;
        if let Some(output) = self
            .work
            .as_ref()
            .and_then(|w| w.output(model, &mut top.state, shifts, seconds, opening_actions, hard_target, comparison, value))
        {
            applied = true;
            if report {
                let stock = top.bars.saturating_add(bars);
                let lmd = top.lmd.saturating_add(cash(stock, false));
                let xp = top.exp.saturating_add(exp);
                let objective = (wl * i128::from(lmd) + we * i128::from(xp)).min(joint);
                capacity = Some(json!({"objective":objective,"lmd":lmd,"exp":xp,"goldBars":stock}));
            }
            exp = exp.min(output.exp);
            bars = bars.min(output.bars);
            station_frontier = output.station_frontier;
            product_frontier_size = output.product_frontier_size;
            recipe_cases = output.recipe_cases;
            coupled_rank = output.rank;
            possible = coupled_rank.is_some();
        }
        top.exp = round_experience_upper(top.exp.saturating_add(exp), quantum);
        top.bars = top.bars.saturating_add(bars);
        top.lmd = top.lmd.saturating_add(cash(top.bars, applied));
        let mut rank = model.rank(&top, true);
        rank.0 = rank.0.min(joint);
        if let Some(coupled) = coupled_rank {
            rank = rank.min(coupled);
        }
        let best_band = |bands: &[CashBand]| bands.iter().filter_map(|b| {
            let exp = round_experience_upper(b.max_exp, quantum);
            (exp >= b.min_exp).then(|| model.terminal_rank(
                b.lmd_upper, exp, node.drones, node.changes, top.bars,
            ))
        }).max();
        let mut cash_bands_report = None;
        if let Some(pairs) = applied.then_some(pairs).flatten() {
            let PairEvidence { work, recipe_masks } = pairs.into_inner();
            if let Some(cases) = recipe_cases.as_mut() {
                for (&mask, lane) in &recipe_masks {
                    if let Some((prior, tightened)) = cases.ranks.get(mask).copied().flatten()
                        .zip(cash_bands(&work, Some(lane), model.options.min_exp)
                            .and_then(|bands| best_band(&bands)))
                    {
                        cases.ranks[mask] = Some(prior.min(tightened));
                    }
                }
                if let Some(tightened) = cases.ranks.iter().flatten().max().copied() {
                    rank = rank.min(tightened);
                }
            }
            if report || (shifts.len() == 1 && opening_actions.is_none() && wl > 0 && we > 0) {
                let mut recipes = BTreeMap::new();
                for lane in recipe_masks.into_values() {
                    for (xp, lmd) in lane { keep_best_cash(&mut recipes, xp, lmd); }
                }
                cash_bands_report = cash_bands(
                    &work, recipe_cases.as_ref().map(|_| &recipes), model.options.min_exp,
                );
                if let Some(banded) = cash_bands_report.as_deref().and_then(best_band) {
                    rank = rank.min(banded);
                }
            }
        }
        Ceiling {
            rank,
            capacity,
            possible,
            station_frontier,
            product_frontier_size,
            recipe_cases,
            qualified_gold_upper: if applied && opening_actions.is_none() {
                qualified_stock.get().map_or(top.bars, |stock| stock.min(top.bars))
            } else { top.bars },
            opening_trade_premium_reduction,
            terminal_trade_premium_reduction,
            cash_bands: cash_bands_report,
            top,
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_disjunction_at_another_station_keeps_the_no_early_case() {
        let cases = super::legacy_coupon_first_cases(11, 6, 4, 3, false).unwrap();
        assert_eq!(super::restrict_legacy_cases_to_station(cases.clone(), true),
            vec![(4, true, false), (4, false, true), (3, true, true)]);
        assert_eq!(super::restrict_legacy_cases_to_station(cases, false), vec![(4, true, false)]);
        let must_earn_early = super::legacy_coupon_first_cases(12, 6, 4, 4, true).unwrap();
        assert!(super::restrict_legacy_cases_to_station(must_earn_early, false).is_empty());
    }

    #[test]
    fn ranking_only_uses_experience_from_bands_that_can_tie() {
        let bands = [
            CashBand { min_exp: 0, max_exp: 119, lmd_upper: 900 },
            CashBand { min_exp: 120, max_exp: 200, lmd_upper: 800 },
            CashBand { min_exp: 201, max_exp: 419, lmd_upper: 550 },
        ];
        assert_eq!(highest_experience_for_primary(&bands, (1,1), 1000, 20), Some(200));
        assert_eq!(highest_experience_for_primary(&bands, (1,1), 1001, 20), None);
        assert_eq!(highest_experience_for_primary(&bands, (1,1), 950, 20), Some(400));
        assert_eq!(highest_experience_for_primary(&bands, (0,1), 950, 20), None);
    }

    #[test]    fn rank_floor_keeps_all_primary_ties_and_uses_optimistic_experience() {
        assert_eq!(cash_floor_for_primary_tie(46_000, 6_000, (1, 1)), Some(40_000));
        assert_eq!(cash_floor_for_primary_tie(46_001, 6_000, (1, 1)), Some(40_001));
        assert_eq!(cash_floor_for_primary_tie(46_001, 6_000, (3, 2)), Some(11_334));
        assert_eq!(cash_floor_for_primary_tie(10, 99, (1, 1)), Some(0));
        assert_eq!(cash_floor_for_primary_tie(10, 1, (0, 1)), None);
        assert_eq!(cash_floor_for_primary_tie(i128::MIN, 1, (1, 1)), None);
    }

    #[test]    fn terminal_premium_credit_does_not_gift_imported_visible_orders_twice() {
        // Four old openings include two exact orders. Their excesses
        // differ from normal new orders and must be carried exactly.
        assert_eq!(terminal_old_surplus_upper(4, Some((2, 700)), 250, 1_000), Some(1_200));
        assert_eq!(terminal_old_surplus_upper(4, None, 250, 1_000), Some(2_000));
        assert_eq!(terminal_old_surplus_upper(4, Some((5, 700)), 250, 1_000), Some(2_000));
        assert_eq!(terminal_old_surplus_upper(4, Some((2, 700)), 250, 10), Some(1_010));
        assert_eq!(terminal_old_surplus_upper(2, Some((2, 1_500)), 250, 1_000), Some(1_500));
    }

    #[test]
    fn terminal_cash_floor_requires_complete_new_premiums_and_fails_open() {
        assert_eq!(terminal_new_premium_cash_floor(53_250, 53_000, 250), Some(1));
        assert_eq!(terminal_new_premium_cash_floor(53_251, 53_000, 250), Some(2));
        assert_eq!(terminal_new_premium_cash_floor(53_000, 53_000, 250), Some(0));
        assert_eq!(terminal_new_premium_cash_floor(53_251, 53_500, 250), Some(0));
        assert_eq!(terminal_new_premium_cash_floor(53_251, 53_000, 0), None);
        assert_eq!(terminal_new_premium_cash_floor(i64::MAX, i128::MIN, 250), None);
    }

    #[test]    fn experience_upper_rounds_down_without_saturating_invalid_arithmetic() {
        assert_eq!(round_experience_upper(7_501, 200), 7_400);
        assert_eq!(round_experience_upper(-310, 200), -400);
        assert_eq!(round_experience_upper(12_000, 200), 12_000);
        assert_eq!(round_experience_upper(i64::MIN, 3), i64::MIN);
    }

    #[test]
    fn cash_band_sweep_matches_pointwise_intersection() {
        let mut seed = 13_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as i64
        };
        for _ in 0..512 {
            let mut lane = || {
                (0..12).map(|_| (next() % 28 - 4, next() % 850 - 200)).collect::<BTreeMap<_, _>>()
            };
            let work = lane();
            let recipe = lane();
            let floor = next() % 32 - 3;
            let bands = cash_bands(&work, Some(&recipe), floor);
            for xp in floor..=26 {
                let point = |m: &BTreeMap<i64, i64>| m.range(xp..).map(|(_, &cash)| cash).max();
                let expected = point(&work).zip(point(&recipe)).map(|(a, b)| a.min(b));
                let actual = bands.as_ref().and_then(|rows| rows.iter()
                    .find(|row| row.min_exp <= xp && xp <= row.max_exp))
                    .map(|row| row.lmd_upper);
                assert_eq!(actual, expected, "floor={floor} xp={xp}");
            }
        }
    }

    #[test]
    fn intersection_is_at_the_same_experience_value() {
        let work = BTreeMap::from([(3, 5), (5, 3), (7, 1)]);
        let recipes = BTreeMap::from([(2, 8), (4, 4), (8, 2)]);
        let bands = cash_bands(&work, Some(&recipes), 0).unwrap();
        for xp in 0..=7 {
            let reference = [&work, &recipes].into_iter()
                .map(|lane| lane.range(xp..).map(|(_, &cash)| cash).max().unwrap())
                .min().unwrap();
            let active: Vec<_> = bands.iter().filter(|b| b.min_exp <= xp && xp <= b.max_exp).collect();
            assert_eq!(active.len(), 1);
            assert_eq!(active[0].lmd_upper, reference);
        }
        assert_eq!(bands.last().unwrap().max_exp, 7);
        assert_eq!(cash_bands(&work, None, 6), Some(vec![CashBand { min_exp: 6, max_exp: 7, lmd_upper: 1 }]));
        assert_eq!(cash_bands(&work, Some(&BTreeMap::new()), 0), None);
        assert_eq!(cash_bands(&work, Some(&recipes), 8), None);

        let a = BTreeMap::from([(0, 10), (8, 1)]);
        let b = BTreeMap::from([(0, 1), (10, 1)]);
        let independent = [&a, &b].into_iter().map(|m| m.iter().map(|(xp, lmd)| xp + lmd).max().unwrap()).min();
        let joint = cash_bands(&a, Some(&b), 0).unwrap().iter().map(|band| band.max_exp + band.lmd_upper).max();
        assert_eq!((independent, joint), (Some(10), Some(9)));
    }
    #[test]
    fn legacy_coupon_disjunction_covers_every_admissible_schedule() {
        for first in 1..=5 {
            for last in 1..=6 {
                for required in 1..=first + last + 3 {
                    for floor in 0..=first {
                        for early in [false, true] {
                            for carry in [false, true] {
                                for earned in floor..=first {
                                    for terminal in 0..=last {
                                        for late in [false, true] {
                                            if early && late || late && terminal == last { continue; }
                                            let total = earned + terminal + i64::from(early || late) + i64::from(carry);
                                            if total < required { continue; }
                                            if let Some(cases) = super::legacy_coupon_first_cases(required, last, first, floor, false) {
                                                assert!(cases.iter().any(|&(min, needs_carry, needs_early)| {
                                                    earned >= min && (!needs_carry || carry) && (!needs_early || early)
                                                }));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(super::legacy_coupon_first_cases(12, 6, 4, 4, true), Some(vec![(4, true, true)]));
        assert_eq!(super::legacy_coupon_first_cases(11, 6, 4, 3, false),
            Some(vec![(4, true, false), (4, false, true), (3, true, true)]));
    }

    #[test]
    fn cash_floor_can_require_first_premiums_without_any_manufacturing_role() {
        assert_eq!(super::period_whole_premiums_needed(52_500, 0, 101, 500, 250, 12, 4, 0), None);
        assert_eq!(super::period_whole_premiums_needed(52_501, 0, 101, 500, 250, 12, 4, 0), Some(1));
        assert_eq!(super::period_whole_premiums_needed(52_501, 0, 101, 500, 250, 12, 6, 0), Some(3));
        assert_eq!(super::period_whole_premiums_needed(52_251, 0, 101, 500, 250, 12, 4, 0), None);
        assert_eq!(super::period_whole_premiums_needed(52_251, 0, 101, 500, 250, 12, 6, 0), Some(2));
        assert_eq!(super::period_whole_premiums_needed(53_251, 0, 101, 500, 250, 12, 4, 0), Some(4));
        assert_eq!(super::period_whole_premiums_needed(53_501, 0, 101, 500, 250, 12, 4, 0), Some(5));
        assert_eq!(super::period_whole_premiums_needed(52_501, 0, 101, 500, 250, 12, 4, 250), None);
    }

    #[test]
    fn terminal_gold_cannot_spend_first_visit_receipts_again() {
        assert_eq!(super::remaining_gold_stock_upper(Some(878), Some(39), 850), 839);
        assert_eq!(super::remaining_gold_stock_upper(Some(878), Some(39), 820), 820);
        assert_eq!(super::remaining_gold_stock_upper(Some(878), None, 850), 850);
        assert_eq!(super::remaining_gold_stock_upper(Some(878), Some(-1), 850), 850);
    }

    #[test]
    fn prepaid_opening_stock_and_terminal_pending_do_not_repeat_a_successful_delivery() {
        use crate::planner::{History, Node, PlayerState, Shift, ShiftActions, ShiftDetail, Step, proof::Trace};
        use std::{collections::BTreeMap, rc::Rc};
        let first = Shift { start: 1, end: 2, visit_at_start: true, visit_at_end: true };
        let actions = Rc::new(ShiftActions { actions_at_start: vec![], operations_at_end: vec![] });
        let mut node = Node {
            state: PlayerState::from_save_str("{}").unwrap(), lmd: 3_500, exp: 0,
            orundum: 0, orundum_materials_spent: BTreeMap::new(), bars: 27, orders: 2,
            changes: 0, staff_room_changes: 0, drones: 0, recovered: 0,
            steps: History::default(), witness: Trace::default(),
        };
        // 20 stored + 5 opening ready + 9 first output - 7 actually paid.
        node.steps.push(Step {
            shift: first, staff_rooms_changed: 0, actions: actions.clone(),
            details: Some(ShiftDetail {
                net_lmd: 3_500, net_exp: 0, net_orundum: 0, gold_bars: 27,
                orundum_drones: 0, orundum_materials_spent: BTreeMap::new(),
                deliver_at_end: vec![serde_json::json!({"goldBars":3}), serde_json::json!({"goldBars":4})],
                drones_spent: 0, natural_drones_recovered: 0, drones_left: 0,
            }),
        });
        let left = super::exact_paid_gold(&node);
        assert_eq!(left, Some(7));
        // A further 4 ready at transition plus 6 final work means
        // 37 before reserve; an independent looser room cap of 42
        // cannot grant the same earlier 5 bars a second time.
        assert_eq!(super::remaining_gold_stock_upper(Some(44), left, 42), 37);
        node.steps.push(Step { shift: first, staff_rooms_changed: 0, actions, details: None });
        assert_eq!(super::exact_paid_gold(&node), None);
        assert_eq!(super::remaining_gold_stock_upper(Some(44), super::exact_paid_gold(&node), 42), 42);
    }

}
