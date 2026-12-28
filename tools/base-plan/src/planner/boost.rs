use std::collections::BTreeSet;

use anyhow::Result;
use dtnext_rules_base as rules;
use dtnext_state::{PlayerState, WalletCurrency};
use serde_json::{json, Value};

use super::{
    collect_action, current_formula, delivery_action, drone_balance, free_formula, gold_order,
    DronePriority, Model, GOLD_BAR,
};

const MAX_BOOST_STEPS: usize = 8;

#[derive(Clone, Copy, PartialEq)]
enum Product {
    Reserve,
    Experience,
}

enum TradeTarget {
    Any,
    Gold,
    Orundum,
}

fn next_order(state: &mut PlayerState, slot: &str) -> Option<i64> {
    state.get_i64(&["building", "rooms", "TRADING", slot, "next", "order"])
}

fn locked_order(state: &mut PlayerState, slot: &str, id: i64) -> Option<Value> {
    dtnext_rules_core::ext::ext_get(state, &["building", "pendingTrade", slot])
        .filter(|order| order["instId"].as_i64() == Some(id))
}

impl TradeTarget {
    fn accepts(&self, state: &mut PlayerState, slot: &str, id: i64) -> bool {
        let diamond = match self {
            Self::Any => return true,
            Self::Gold => false,
            Self::Orundum => true,
        };
        match locked_order(state, slot, id) {
            Some(order) if diamond => order["type"].as_str() == Some("O_DIAMOND"),
            Some(order) => gold_order(slot, &order).is_some(),
            None => {
                let strategy = state.get_str(&["building", "rooms", "TRADING", slot, "strategy"]);
                (strategy.as_deref() == Some("O_DIAMOND")) == diamond
            }
        }
    }
}

struct FactoryTrial {
    state: PlayerState,
    outcome: rules::AccelerateSolutionOutcome,
}

pub(super) struct Boost {
    pub(super) state: PlayerState,
    pub(super) cost: i64,
    gain: i64,
    pub(super) actions: Vec<Value>,
    pub(super) deliveries: Vec<Value>,
}

impl Boost {
    fn initial(state: &PlayerState) -> Self {
        Self {
            state: state.fork(),
            cost: 0,
            gain: 0,
            actions: Vec::new(),
            deliveries: Vec::new(),
        }
    }

    fn copy(&self) -> Self {
        Self {
            state: self.state.fork(),
            cost: self.cost,
            gain: self.gain,
            actions: self.actions.clone(),
            deliveries: self.deliveries.clone(),
        }
    }

    fn append(&mut self, step: Self) {
        self.state = step.state;
        self.cost += step.cost;
        self.gain = self.gain.saturating_add(step.gain);
        self.actions.extend(step.actions);
        self.deliveries.extend(step.deliveries);
    }

    fn record_deliveries(&mut self, deliveries: Vec<Value>) {
        self.actions.extend(deliveries.iter().map(delivery_action));
        self.deliveries.extend(deliveries);
    }

    fn follow(&self, mut next: Self) -> Self {
        next.cost += self.cost;
        next.gain = next.gain.saturating_add(self.gain);
        next.actions.splice(..0, self.actions.iter().cloned());
        next.deliveries.splice(..0, self.deliveries.iter().cloned());
        next
    }

    fn score(&self) -> (i64, std::cmp::Reverse<i64>, std::cmp::Reverse<usize>) {
        (
            self.gain,
            std::cmp::Reverse(self.cost),
            std::cmp::Reverse(self.actions.len()),
        )
    }
}

fn efficiency_gt(a: &Boost, b: &Boost) -> bool {
    let left = i128::from(a.gain) * i128::from(b.cost);
    let right = i128::from(b.gain) * i128::from(a.cost);
    (left, a.score()) > (right, b.score())
}

impl Model<'_> {
    pub(super) fn boost_visit(
        &self,
        state: &PlayerState,
        now: i64,
        budget: i64,
        opening_orundum: Option<i64>,
    ) -> Result<(Boost, i64)> {
        let mut plan = Boost::initial(state);
        let priority = self.options.drone_priority;
        if priority != DronePriority::ExperienceOnly {
            self.boost_products(&mut plan, now, budget, Product::Reserve)?;
        }
        if priority != DronePriority::TradeFirst {
            self.boost_products(&mut plan, now, budget, Product::Experience)?;
        }
        let mut orundum_drones = 0;
        if priority != DronePriority::ExperienceOnly {
            if let Some(opening) = opening_orundum {
                let before = plan.cost;
                self.boost_orundum_orders(&mut plan, now, budget, opening)?;
                orundum_drones = plan.cost - before;
            }
            if plan.cost < budget {
                let trades = self.boost_plan(&plan.state, now, budget - plan.cost)?;
                plan.append(trades);
            }
        }
        if priority == DronePriority::TradeFirst && self.rooms.iter().any(|r| r.production.enabled) {
            self.boost_products(&mut plan, now, budget, Product::Experience)?;
        }
        if self.drain_natural_drones {
            self.drain_drones(&mut plan, now, budget)?;
        }
        Ok((plan, orundum_drones))
    }

    fn trade_boost(
        &self,
        state: &mut PlayerState,
        slot: &str,
        target: TradeTarget,
        budget: i64,
        now: i64,
    ) -> Result<Option<(i64, Boost)>> {
        let Some(id) = next_order(state, slot).filter(|&id| target.accepts(state, slot, id)) else {
            return Ok(None);
        };
        let mut step = Boost::initial(state);
        let outcome = self.accelerate_trade(&mut step.state, slot, id, budget, now)?;
        if !outcome.applied {
            return Ok(None);
        }
        step.cost = outcome.drone_cost;
        step.actions.push(json!({"route":"/building/accelerateOrder",
            "body":{"slotId":slot,"orderId":id,"cost":step.cost}}));
        Ok(Some((id, step)))
    }

    fn boost_orundum_orders(
        &self,
        plan: &mut Boost,
        now: i64,
        budget: i64,
        opening: i64,
    ) -> Result<()> {
        let Some(target) = self.options.orundum.as_ref().filter(|p| p.accelerate_orders) else {
            return Ok(());
        };
        while plan.cost < budget
            && plan.state.wallet_balance(WalletCurrency::DiamondShard).saturating_sub(opening) < target.min
        {
            let Some((id, mut step)) = self.trade_boost(
                &mut plan.state, &target.trade_slot, TradeTarget::Orundum, budget - plan.cost, now,
            )? else {
                break;
            };
            let delivered = self.deliver_orundum(&mut step.state, now, Some(id))?;
            if delivered.is_empty() {
                break;
            }
            step.record_deliveries(delivered);
            plan.append(step);
        }
        Ok(())
    }

    fn boost_formula(&self, state: &mut PlayerState, slot: &str) -> Option<&rules::ManufactFormula> {
        let id = current_formula(state, slot)?;
        self.formulas.get(&id).copied()
            .filter(|f| f.count > 0 && f.cost_point > 0 && free_formula(f))
    }

    fn factory_trial(
        &self,
        state: &PlayerState,
        slot: &String,
        cost: i64,
        now: i64,
    ) -> Result<Option<FactoryTrial>> {
        let mut trial = state.fork();
        let outcome = self.accelerate_factory(&mut trial, slot, Some(cost), now)?;
        Ok(outcome.applied.then_some(FactoryTrial { state: trial, outcome }))
    }

    fn collect_trial(&self, trial: FactoryTrial, now: i64) -> Result<Boost> {
        let FactoryTrial { mut state, outcome } = trial;
        let slot = &outcome.slot_id;
        let cost = outcome.drone_cost;
        let mut actions = vec![json!({"route":"/building/accelerateSolution",
            "body":{"slotId":slot,"cost":cost}})];
        if outcome.produced > 0 {
            let slots = std::slice::from_ref(slot);
            self.collect(&mut state, slots, 1, now)?;
            actions.push(collect_action(slots));
        }
        Ok(Boost { state, cost, gain: 0, actions, deliveries: Vec::new() })
    }

    fn boost_moves(
        &self,
        state: &mut PlayerState,
        now: i64,
        budget: i64,
        allow_setup: bool,
    ) -> Result<Vec<Boost>> {
        let budget = budget.min(drone_balance(state));
        if budget <= 0 {
            return Ok(Vec::new());
        }
        let before = state.wallet_balance(WalletCurrency::Gold);
        let available = state
            .inventory_count(GOLD_BAR)
            .saturating_sub(self.delivery_floor);
        let mut orders = self.gold_orders(state);
        if allow_setup {
            for r in self.rooms.iter().filter(|r| r.kind == "TRADING") {
                if let Some(order) = next_order(state, &r.id)
                    .and_then(|id| locked_order(state, &r.id, id))
                    .and_then(|order| gold_order(&r.id, &order))
                {
                    orders.push(order);
                }
            }
        }
        let needs: BTreeSet<_> = orders
            .iter()
            .map(|o| o.cost.saturating_sub(available))
            .filter(|&n| n > 0)
            .collect();
        let mut moves = Vec::new();
        for room in &self.rooms {
            if room.kind == "TRADING" {
                let Some((id, mut step)) =
                    self.trade_boost(state, &room.id, TradeTarget::Any, budget, now)?
                else {
                    continue;
                };
                let useful = allow_setup
                    && self.gold_orders(&mut step.state).iter()
                        .any(|order| order.slot == room.id && order.id == id);
                if let Some(step) = self.finish_boost(step, now, before, useful)? {
                    moves.push(step);
                }
            } else if room.kind == "MANUFACTURE" && !needs.is_empty() {
                let Some(formula) = self.boost_formula(state, &room.id)
                    .filter(|f| f.item_id == GOLD_BAR)
                else {
                    continue;
                };
                let mut costs = BTreeSet::new();
                for need in needs.iter().take(if allow_setup { 3 } else { 1 }) {
                    let units = need.saturating_add(formula.count - 1) / formula.count;
                    let cost = formula.drone_cost(state, &room.id, units, self.manufact_drone_unit);
                    if cost <= budget {
                        costs.insert(cost);
                    }
                }
                for cost in costs {
                    let Some(trial) = self.factory_trial(state, &room.id, cost, now)?
                        .filter(|trial| trial.outcome.produced > 0)
                    else {
                        continue;
                    };
                    let mut step = self.collect_trial(trial, now)?;
                    let useful = allow_setup
                        && step.state.inventory_count(GOLD_BAR) > state.inventory_count(GOLD_BAR);
                    if let Some(step) = self.finish_boost(step, now, before, useful)? {
                        moves.push(step);
                    }
                }
            }
        }
        Ok(moves)
    }

    fn finish_boost(
        &self,
        mut step: Boost,
        now: i64,
        before: i64,
        allow_no_gain: bool,
    ) -> Result<Option<Boost>> {
        let deliveries = self.deliver(&mut step.state, now)?;
        step.gain = step.state.wallet_balance(WalletCurrency::Gold).saturating_sub(before);
        if step.gain < 0 || (!allow_no_gain && step.gain == 0) {
            return Ok(None);
        }
        step.record_deliveries(deliveries);
        Ok(Some(step))
    }

    fn boost_plan(&self, state: &PlayerState, now: i64, budget: i64) -> Result<Boost> {
        let mut greedy = Boost::initial(state);
        for _ in 0..MAX_BOOST_STEPS {
            let next = self
                .boost_moves(&mut greedy.state, now, budget - greedy.cost, false)?
                .into_iter()
                .reduce(|a, b| if efficiency_gt(&b, &a) { b } else { a });
            let Some(next) = next else {
                break;
            };
            greedy.append(next);
        }
        if self.boost_beam == 1 {
            return Ok(greedy);
        }
        // 贪心方案是下限。束搜索尝试不同顺序，但不会为了准备动作而降低本次结算收益。
        let mut best = greedy;
        let mut frontier = vec![Boost::initial(state)];
        for _ in 0..MAX_BOOST_STEPS {
            let mut children = Vec::new();
            for mut prefix in frontier {
                for next in self.boost_moves(&mut prefix.state, now, budget - prefix.cost, true)? {
                    children.push(prefix.follow(next));
                }
            }
            if children.is_empty() {
                break;
            }
            children.sort_by_key(|node| std::cmp::Reverse(node.score()));
            if children[0].score() > best.score() {
                best = children[0].copy();
            }
            // 保留一个高效率分支，避免每轮都把无人机全部花在最大单上。
            let efficient = children
                .iter()
                .enumerate()
                .reduce(|a, b| if efficiency_gt(b.1, a.1) { b } else { a })
                .map_or(0, |(i, _)| i);
            if efficient >= self.boost_beam {
                children.swap(self.boost_beam - 1, efficient);
            }
            children.truncate(self.boost_beam);
            frontier = children;
        }
        Ok(best)
    }

    fn boost_products(
        &self,
        plan: &mut Boost,
        now: i64,
        budget: i64,
        product: Product,
    ) -> Result<()> {
        while plan.cost < budget {
            if product == Product::Reserve && plan.state.inventory_count(GOLD_BAR) >= self.delivery_floor {
                break;
            }
            let left = budget - plan.cost;
            let mut best = None::<(i64, FactoryTrial)>;
            for room in self.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
                let Some(f) = self.boost_formula(&mut plan.state, &room.id) else {
                    continue;
                };
                let unit_value = match product {
                    Product::Reserve if f.item_id == GOLD_BAR => 1,
                    Product::Reserve => continue,
                    Product::Experience => match self.exp_items.get(&f.item_id) {
                        Some(value) => *value,
                        None => continue,
                    },
                };
                let cost = f.drone_cost(&mut plan.state, &room.id, 1, self.manufact_drone_unit);
                if cost > left {
                    continue;
                }
                let Some(trial) = self.factory_trial(&plan.state, &room.id, cost, now)?
                    .filter(|trial| trial.outcome.produced > 0)
                else {
                    continue;
                };
                let value = unit_value
                    .saturating_mul(f.count)
                    .saturating_mul(trial.outcome.produced);
                if best.as_ref().is_none_or(|(other, candidate)| {
                    i128::from(value) * i128::from(candidate.outcome.drone_cost)
                        > i128::from(*other) * i128::from(trial.outcome.drone_cost)
                }) {
                    best = Some((value, trial));
                }
            }
            let Some((_, trial)) = best else {
                break;
            };
            plan.append(self.collect_trial(trial, now)?);
        }
        Ok(())
    }

    fn drain_drones(&self, plan: &mut Boost, now: i64, budget: i64) -> Result<()> {
        let exp_only = self.options.drone_priority == DronePriority::ExperienceOnly;
        while plan.cost < budget {
            let left = budget - plan.cost;
            let before = plan.state.wallet_balance(WalletCurrency::Gold);
            let mut trades = Vec::new();
            for room in self.rooms.iter().filter(|r| r.kind == "TRADING" && !exp_only) {
                let Some((_, step)) =
                    self.trade_boost(&mut plan.state, &room.id, TradeTarget::Gold, left, now)?
                else {
                    continue;
                };
                if let Some(step) = self.finish_boost(step, now, before, true)? {
                    trades.push(step);
                }
            }
            if let Some(next) = trades.into_iter().max_by_key(Boost::score) {
                plan.append(next);
                continue;
            }
            let mut next = None;
            for room in self.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
                let Some(f) = self.boost_formula(&mut plan.state, &room.id).filter(|f| {
                    (!exp_only && f.item_id == GOLD_BAR)
                        || ((exp_only || room.production.enabled)
                            && self.exp_items.contains_key(&f.item_id))
                }) else {
                    continue;
                };
                let cost = f.drone_cost(&mut plan.state, &room.id, 1, self.manufact_drone_unit).min(left);
                let Some(trial) = self.factory_trial(&plan.state, &room.id, cost, now)? else {
                    continue;
                };
                let step = self.collect_trial(trial, now)?;
                next = if exp_only {
                    Some(step)
                } else {
                    self.finish_boost(step, now, before, true)?
                };
                if next.is_some() {
                    break;
                }
            }
            let Some(next) = next else {
                break;
            };
            plan.append(next);
        }
        Ok(())
    }
}
