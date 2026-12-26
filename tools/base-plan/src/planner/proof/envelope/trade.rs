use super::*;

pub(super) struct TradeBudget {
    lmd_limit: i64,
    order_budget: i64,
    pub(super) opening_reduction: i64,
    pub(super) terminal_reduction: i64,
}

struct Station<'a> {
    id: &'a str,
    room: &'a Value,
    prior: &'a [i64],
    desired: &'a [i64],
    vacant: bool,
    exact_lock: bool,
}

impl CeilingPlan<'_> {
    pub(super) fn trade_budget(&self, state: &mut PlayerState) -> TradeBudget {
        let mut budget = TradeBudget {
            lmd_limit: self.envelope.lmd.saturating_mul(self.visits),
            order_budget: self.remaining_orders(state),
            opening_reduction: 0,
            terminal_reduction: 0,
        };
        if self.visits == 2 && self.shifts.len() == 2 && self.node.steps.iter().next().is_none() {
            if let Some(cap) = self.envelope.role_free_root_premium_upper.get() {
                budget.order_budget = budget.order_budget.min(cap);
            }
        }
        if let Some(cap) = self.fixed_opening_order_cap(state) {
            let revised = budget.order_budget.min(cap);
            budget.opening_reduction = budget.order_budget.saturating_sub(revised);
            budget.order_budget = revised;
        }
        // 只有本班能直接抵达下一次收单时，才可用固定阵容替代一次仓容。
        if let Some(selection) = self.opening_actions.filter(|c| {
            c.fixed_traders && self.shifts[0].can_plan() && self.shifts[0].visit_at_end
                && rules::trading::PRODUCTION_IDLE.enabled(state)
        }) {
            self.apply_fixed_traders(state, selection.actions, &mut budget);
        }
        budget
    }

    fn remaining_orders(&self, state: &mut PlayerState) -> i64 {
        let Some(bound) = &self.envelope.long_orders else { return i64::MAX };
        let remaining = self.envelope
            .remaining_premiums(self.model, state, self.shifts, self.opening_actions.is_none())
            .map(|(count, _)| count)
            .unwrap_or(bound.max_orders)
            .min(bound.max_orders);
        // 导入收益另计，无法区分其来源时不扣次。没有明细的步骤同样放宽。
        if self.envelope.imported_premium != 0 {
            return remaining;
        }
        let used = self.node.steps.iter()
            .filter_map(|step| step.details.as_ref())
            .flat_map(|s| &s.deliver_at_end)
            .filter(|o| {
                o["goldBars"].as_i64().zip(o["lmd"].as_i64())
                    .is_some_and(|(n, v)| v > n.saturating_mul(self.model.trading.gold_rate))
            })
            .count();
        remaining.min((bound.max_orders - used as i64).max(0))
    }

    fn fixed_opening_order_cap(&self, state: &mut PlayerState) -> Option<i64> {
        let [first, second] = self.shifts else { return None };
        if self.visits != 2 || self.node.steps.iter().next().is_some() || first.end != second.start
            || !second.visit_at_end || !second.can_plan()
        {
            return None;
        }
        let selection = self.opening_actions.filter(|c| c.fixed_traders)?;
        let long = self.envelope.long_orders.as_ref()?;
        let full = *long.full_orders.first()?;
        let chosen = self.envelope.fixed_opening_trade_premiums(
            self.model, state, *first, selection.actions,
        )?;
        // 只替换首班新单的额度，旧单、跨班单和后续新单的额度不变。
        let discount = full.saturating_sub(chosen).max(0);
        Some(long.max_orders.saturating_sub(discount))
    }

    fn apply_fixed_traders(&self, state: &mut PlayerState, actions: &[Action], budget: &mut TradeBudget) {
        let opening_clock = rules::accrue::building_clock(state);
        let start = self.shifts[0].start;
        let bound = self.envelope.long_orders.as_ref();
        let mut anchored = bound.is_some();
        let mut possible_new = Some((0_i64, 0_i64));
        let mut prior_holder = false;
        let mut premium_on_hand = 0_i64;
        let holder = bound.map(|b| b.holder);
        for (id, capacity) in &self.envelope.trade_capacity {
            let prior = room_ids(state, id);
            let desired = actions.iter().find_map(|a| match a {
                Action::Assign(slot, crew) if slot == id => Some(crew.as_slice()),
                _ => None,
            }).unwrap_or(&prior);
            let vacant = desired.iter().all(|&w| w <= 0);
            let exact_vacancy = vacant && opening_clock == Some(start);
            let exact_lock = opening_clock == Some(start)
                && rules::trading::has_blocking_opening_lock(state, id, start);
            let opening_lock_blocks = self.visits == 1 && exact_lock;
            if let Some(person) = holder {
                prior_holder |= prior.contains(&person) && !opening_lock_blocks;
            }
            let Some(room) = state.get(&["building", "rooms", "TRADING", id]) else {
                anchored = false;
                continue;
            };
            let station = Station { id, room: &room, prior: &prior, desired, vacant, exact_lock };
            let Some((stock, pending)) = station.orders(state, start) else {
                anchored = false;
                continue;
            };
            if self.visits == 1 && pending.is_none()
                && room["next"]["maxPoint"].as_i64().zip(room["next"]["processPoint"].as_f64())
                    .is_none_or(|(max, left)| !left.is_finite() || left < max as f64)
            {
                // 缺少锁单记录的旧计时仍可能在换班后溢价，只放宽溢价次数。
                anchored = false;
            }
            if self.visits == 1 && holder.is_some_and(|person| desired.contains(&person)) {
                let site = bound.and_then(|bound| station.new_premiums(self, state, bound));
                // 持有者有任一候选站无法定界时，保留全局额度。
                possible_new = possible_new.zip(site).map(|((a, b), (c, d))| (a.max(c), b.max(d)));
            }
            // 同时刻清空且停工的站无法继续推进未完成的锁单。
            let payable = pending.as_ref().filter(|_| !(exact_vacancy && opening_lock_blocks));
            let mut cash = 0_i64;
            let mut premiums = 0_i64;
            for order in stock.iter().chain(payable).filter_map(|o| gold_order(id, o)) {
                cash = cash.saturating_add(order.lmd.max(0));
                premiums += i64::from(order.lmd > self.model.trading.gold_rate.saturating_mul(order.cost));
            }
            premium_on_hand = premium_on_hand.saturating_add(premiums);
            if let Some(capped) = station.cash_ceiling(self, state, opening_clock, payable, cash) {
                budget.lmd_limit = budget.lmd_limit.saturating_sub(capacity.saturating_sub(capped).max(0));
            }
        }

        if self.visits != 1 || !anchored {
            return;
        }
        if let Some((bound, (broad, fixed_crew))) = bound.zip(possible_new) {
            let credit = premium_on_hand.saturating_add(bound.imported_clocks)
                .saturating_add(i64::from(prior_holder));
            let before = budget.order_budget.min(broad.saturating_add(credit));
            budget.order_budget = before.min(fixed_crew.saturating_add(credit));
            budget.terminal_reduction = before.saturating_sub(budget.order_budget);
        }
    }
}

impl Station<'_> {
    fn orders(&self, state: &mut PlayerState, start: i64) -> Option<(&[Value], Option<Value>)> {
        let stock = self.room["stock"].as_array()?;
        let on_time = self.room["lastUpdateTime"].as_i64().is_some_and(|x| x >= start);
        if !on_time || self.room["strategy"].as_str() != Some("O_GOLD") {
            return None;
        }
        let pending = dtnext_rules_core::ext::ext_get(state, &["building", "pendingTrade", self.id]);
        let valid = pending.as_ref().is_none_or(|order| {
            self.room["next"]["order"].as_i64().zip(order["instId"].as_i64())
                .is_some_and(|(a, b)| a >= 0 && a == b)
        });
        valid.then_some((stock.as_slice(), pending))
    }

    fn new_premiums(
        &self, plan: &CeilingPlan<'_>, state: &mut PlayerState, bound: &rules::trading::LongOrderBound,
    ) -> Option<(i64, i64)> {
        let shift = plan.shifts[0];
        let duration = shift.end.checked_sub(shift.start)?;
        let broad = bound.new_in_station(state, self.id, shift.start, plan.seconds)?;
        if !self.exact_lock || plan.shifts.len() != 1 {
            return Some((broad, broad));
        }
        let work = bound.required_locked_opening_work(state, self.id, shift.start);
        let cap = self.room["buff"]["speed"].as_f64()
            .and_then(|old| bound.crew_new_long_cap_after_incoming(
                self.prior, self.desired, old, duration, work,
            ))
            .map_or(broad, |by_crew| broad.min(by_crew));
        Some((broad, cap))
    }

    fn cash_ceiling(
        &self, plan: &CeilingPlan<'_>, state: &mut PlayerState, opening_clock: Option<i64>,
        payable: Option<&Value>, cash: i64,
    ) -> Option<i64> {
        let shift = plan.shifts[0];
        if self.vacant {
            // 零进度旧单可能在同一时刻更早的调岗结算中完成。
            let not_due_at_opening = opening_clock.is_some_and(|latest| latest >= shift.start)
                && self.room["next"]["processPoint"].as_f64().is_some_and(|p| p.is_finite() && p > 0.0);
            return not_due_at_opening.then_some(cash);
        }
        let bound = plan.envelope.long_orders.as_ref()?;
        let speed = self.room["buff"]["speed"].as_f64()?;
        let opening_lock_credited = self.exact_lock && payable.and_then(|order| gold_order(self.id, order)).is_some();
        let options = plan.model.options;
        // 锁单已计收益时，先扣除新单前必需的工时，给浮点边界留一点余量。
        let incoming = if plan.visits == 1 && plan.shifts.len() == 1 && opening_lock_credited
            && options.max_drones == 0 && !options.drain_natural_drones && options.orundum.is_none()
        {
            bound.required_locked_opening_work(state, self.id, shift.start).saturating_sub(1).max(0)
        } else { 0 };
        bound.pending_crew_cash_ceiling(
            self.prior, self.desired, speed, shift.end - shift.start, plan.model.trading.gold_rate,
            opening_lock_credited, incoming,
        ).map(|from_work| from_work.saturating_add(cash))
    }
}

impl TradeBudget {
    pub(super) fn cash(&self, plan: &CeilingPlan<'_>, bars: i64, batches: bool) -> i64 {
        let available = bars.saturating_sub(plan.keep).max(0);
        // 只有长单能溢价时，每领取一次加成至少需要四根。
        let gain = match plan.envelope.long_bonus {
            Some(bonus) if batches => {
                let unit = i128::from(plan.model.trading.gold_rate);
                let bonus = i128::from(bonus);
                let count = (available / 4).min(self.order_budget);
                let mut payout = i128::from(available) * unit + i128::from(count) * bonus;
                // 普通单最少两根。余一根时只能放弃这根，或少领一笔溢价。
                if !plan.envelope.imported_unit_orders && available - count * 4 == 1 {
                    payout -= if available == 1 { unit } else { unit.min(bonus) };
                }
                payout.min(i128::from(i64::MAX)) as i64
            }
            _ => available.saturating_mul(plan.envelope.price),
        };
        gain.saturating_add(plan.extra).min(self.lmd_limit)
    }
}
