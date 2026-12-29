use super::*;

/// Necessary disjunction for a uniquely located legacy premium.
/// If earned late, it displaces at least one fresh terminal premium.
pub(super) fn legacy_coupon_first_cases(required: i64, last: i64, first: i64, first_floor: i64,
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

/// 提前获得旧单溢价要求持有者在对应站工作。
pub(in super::super) fn legacy_cases_for_fixed_station(
    opening: &super::super::gold_requirement::OpeningPremium,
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

pub(super) fn remaining_gold_stock_upper(whole: Option<i64>, spent: Option<i64>, terminal: i64) -> i64 {
    whole.zip(spent).filter(|&(all, used)| all >= 0 && used >= 0 && used <= all)
        .and_then(|(all, used)| all.checked_sub(used)).map_or(terminal, |left| terminal.min(left))
}

pub(super) fn exact_paid_gold(node: &Node) -> Option<i64> {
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
pub(super) fn terminal_old_surplus_upper(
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

impl Envelope {
    /// Exclude realizing every coupon without assuming anything about
    /// manufacturing or support assignments. Keep the raw per-period
    /// counts for phase/carry deductions and intersect only numeric budgets.
    pub(in super::super) fn certify_role_free_root_premium_upper(
        &self, model: &Model<'_>, opening: &Node, shifts: &[Shift], pool: &[i64],
        deadline: Option<std::time::Instant>,
    ) {
        if super::super::expired(deadline) || self.tried_role_free_root_premium_upper.replace(true) { return; }
        let local = std::time::Instant::now().checked_add(std::time::Duration::from_secs(4));
        let deadline = deadline.into_iter().chain(local).min();
        let cap = (|| {
            let [first, last] = shifts else { return None; };
            if !first.can_plan() || !last.can_plan() || !first.visit_at_end || !last.visit_at_end
                || first.end != last.start || model.options.uses_drones_or_orundum()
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
                &clock, slot, &catalog, full_first, true, None, || super::super::expired(deadline),
                allowed, |_| false,
            )?;
            compatible.is_empty().then(|| long.max_orders.checked_sub(1)).flatten()
        })();
        self.role_free_root_premium_upper.set(cap);
    }

    /// 在约束本班持有者前，先足额计入旧单、交接及其他班次的溢价。
    pub(in super::super) fn independent_visit_premiums(
        &self, model: &Model<'_>, opening: &Node, shifts: &[Shift], pool: &[i64], maximum_gold: i64,
        deadline: Option<std::time::Instant>,
    ) -> Option<super::super::gold_requirement::OpeningPremium> {
        let [first, second] = shifts else { return None; };
        let goal = model.options.min_lmd;
        if goal <= 0 || first.end != second.start || !first.can_plan() || !second.can_plan()
            || !first.visit_at_end || !second.visit_at_end || model.staff_limit(opening) == 0 {
            return None;
        }
        let long = self.long_orders.as_ref()?;
        // 排班未生效前即将完成的订单或零耗时锁单可能改变溢价归属。
        long.first_synchronized_ids?;
        let price = model.trading.gold_rate;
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
        super::super::trade_opening::TradeOpening::capture(&mut state, long.holder, need.max(1), *first)?;
        let seconds = first.end.checked_sub(first.start)?;
        long.crew_order_clock(&mut state, first.start, seconds)?;
        let allowed = |id| pool.binary_search(&id).is_ok();
        let mut boundary_clock = if requires_fresh_boundary_lock && !super::super::expired(deadline) {
            // The one extra credit may lock at the boundary with zero
            // work, on the outgoing station even if the holder moves.
            // Grant that event freely; require only a fresh eligible ID
            // in time. The full first orders consumed the old current ID.
            long.crew_order_clock_after_paying_premiums(
                &mut state, first.start, seconds, need, None, allowed)
        } else { None };
        let force_legacy_here = (requires_fresh_boundary_lock && !model.options.uses_drones_or_orundum())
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
                let boundary = boundary_clock.as_ref().filter(|_| !super::super::expired(deadline))
                    .and_then(|clock| {
                        let catalog = long.crew_seat_catalog(clock, &mut state, &site.id)?;
                        long.opening_trade_factory_footprints(clock, &site.id, &catalog,
                            need, true, None, || super::super::expired(deadline), allowed, |_| false)
                    });
                if boundary.is_none_or(|rows| !rows.is_empty()) {
                    permitted.insert(site.id.clone());
                }
            }
        }
        Some(super::super::gold_requirement::OpeningPremium {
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

    pub(super) fn remaining_premiums(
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
        let rate = model.trading.gold_rate;
        // 末班持有者只能在一站工作。站位未定时每站单独扣除其接手的订单。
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
}
