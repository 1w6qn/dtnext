//! 无人机候选、预算分配与加速收益。

use std::collections::BTreeSet;

use anyhow::Result;
use dtnext_rules as rules;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{
    collect_action, current_formula, delivery_action, free_formula, gold_order, DronePriority,
    Model, GOLD_BAR,
};

const MAX_BOOST_STEPS: usize = 8;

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
    fn boost_moves(
        &self,
        state: &mut PlayerState,
        now: i64,
        budget: i64,
        allow_setup: bool,
    ) -> Result<Vec<Boost>> {
        let budget = budget.min(
            state
                .get_i64(&["building", "status", "labor", "value"])
                .unwrap_or_default(),
        );
        if budget <= 0 {
            return Ok(Vec::new());
        }
        let before = state.get_i64(&["status", "gold"]).unwrap_or_default();
        let available = state.inventory_count(GOLD_BAR).saturating_sub(self.delivery_floor);
        let mut orders = self.gold_orders(state);
        if allow_setup {
            for r in self.rooms.iter().filter(|r| r.kind == "TRADING") {
                let next = state.get_i64(&["building", "rooms", "TRADING", &r.id, "next", "order"]);
                if let Some(order) =
                    rules::ext::ext_get(state, &["building", "pendingTrade", &r.id])
                        .and_then(|v| gold_order(&r.id, &v))
                        .filter(|o| Some(o.id) == next)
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
                let Some(id) =
                    state.get_i64(&["building", "rooms", "TRADING", &room.id, "next", "order"])
                else {
                    continue;
                };
                let mut trial = state.fork();
                let result = rules::accelerate_order(
                    &mut trial,
                    self.tick.trading,
                    &room.id,
                    id,
                    Some(budget),
                    now,
                    Some(self.package),
                )?;
                if !result.applied || result.drone_cost <= 0 {
                    continue;
                }
                let useful = allow_setup
                    && self
                        .gold_orders(&mut trial)
                        .iter()
                        .any(|order| order.slot == room.id && order.id == id);
                let actions = vec![json!({"route":"/building/accelerateOrder",
                    "body":{"slotId":room.id,"orderId":id,"cost":result.drone_cost}})];
                if let Some(step) =
                    self.finish_boost(trial, now, before, result.drone_cost, actions, useful)?
                {
                    moves.push(step);
                }
            } else if room.kind == "MANUFACTURE" && !needs.is_empty() {
                let Some(id) = current_formula(state, &room.id) else {
                    continue;
                };
                let Some(formula) = self
                    .formulas
                    .get(&id)
                    .filter(|f| f.item_id == GOLD_BAR && f.count > 0 && free_formula(f))
                else {
                    continue;
                };
                let point = state
                    .get_f64(&["building", "rooms", "MANUFACTURE", &room.id, "processPoint"])
                    .unwrap_or_default();
                let per_drone = rules::manufact_reduce_time_unit(self.package);
                let mut costs = BTreeSet::new();
                for need in needs.iter().take(if allow_setup { 3 } else { 1 }) {
                    let units = need.saturating_add(formula.count - 1) / formula.count;
                    let cost = (((units as f64 * formula.cost_point as f64 - point)
                        / per_drone as f64)
                        .ceil() as i64)
                        .max(1);
                    if cost <= budget {
                        costs.insert(cost);
                    }
                }
                for cost in costs {
                    let mut trial = state.fork();
                    let result = rules::accelerate_solution(
                        &mut trial,
                        self.tick.formulas,
                        &room.id,
                        Some(cost),
                        per_drone,
                        now,
                    )?;
                    if !result.applied || result.produced == 0 {
                        continue;
                    }
                    let slots = std::slice::from_ref(&room.id);
                    rules::settle_manufacture(
                        &mut trial,
                        Some(self.package),
                        self.tick.formulas,
                        slots,
                        1,
                        self.input_capacity,
                        now,
                    )?;
                    let useful = allow_setup
                        && trial.inventory_count(GOLD_BAR) > state.inventory_count(GOLD_BAR);
                    let actions = vec![
                        json!({"route":"/building/accelerateSolution",
                        "body":{"slotId":room.id,"cost":result.drone_cost}}),
                        collect_action(slots),
                    ];
                    if let Some(step) =
                        self.finish_boost(trial, now, before, result.drone_cost, actions, useful)?
                    {
                        moves.push(step);
                    }
                }
            }
        }
        Ok(moves)
    }

    fn finish_boost(
        &self,
        mut state: PlayerState,
        now: i64,
        before: i64,
        cost: i64,
        mut actions: Vec<Value>,
        allow_no_gain: bool,
    ) -> Result<Option<Boost>> {
        if cost <= 0 {
            return Ok(None);
        }
        let deliveries = self.deliver(&mut state, now)?;
        let gain = state
            .get_i64(&["status", "gold"])
            .unwrap_or_default()
            .saturating_sub(before);
        if gain < 0 || (!allow_no_gain && gain == 0) {
            return Ok(None);
        }
        actions.extend(deliveries.iter().map(delivery_action));
        Ok(Some(Boost {
            state,
            cost,
            gain,
            actions,
            deliveries,
        }))
    }

    pub(super) fn boost_plan(&self, state: &PlayerState, now: i64, budget: i64) -> Result<Boost> {
        let mut greedy = Boost::initial(state);
        if budget <= 0 {
            return Ok(greedy);
        }
        for _ in 0..MAX_BOOST_STEPS {
            let next = self
                .boost_moves(&mut greedy.state, now, budget - greedy.cost, false)?
                .into_iter()
                .reduce(|a, b| if efficiency_gt(&b, &a) { b } else { a });
            let Some(next) = next else {
                break;
            };
            greedy = greedy.follow(next);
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

    // 收完可立即兑现的收益后，把余额用于会留下真实生产进度的加速。
    pub(super) fn boost_experience(
        &self,
        state: &PlayerState,
        now: i64,
        budget: i64,
    ) -> Result<Boost> {
        let mut result = Boost::initial(state);
        let per_drone = rules::manufact_reduce_time_unit(self.package).max(1);
        while result.cost < budget {
            let left = budget - result.cost;
            let mut best = None::<(i64, i64, String, PlayerState)>;
            for room in self.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
                let Some(f) = current_formula(&mut result.state, &room.id)
                    .and_then(|id| self.formulas.get(&id))
                    .filter(|f| self.exp_items.contains_key(&f.item_id) && free_formula(f))
                else {
                    continue;
                };
                let mut trial = result.state.fork();
                let step = rules::accelerate_solution(
                    &mut trial,
                    self.tick.formulas,
                    &room.id,
                    None,
                    per_drone,
                    now,
                )?;
                if !step.applied || step.produced == 0 || !(1..=left).contains(&step.drone_cost) {
                    continue;
                }
                let exp = self.exp_items[&f.item_id]
                    .saturating_mul(f.count)
                    .saturating_mul(step.produced);
                if best.as_ref().is_none_or(|(other, other_cost, _, _)| {
                    i128::from(exp) * i128::from(*other_cost)
                        > i128::from(*other) * i128::from(step.drone_cost)
                }) {
                    best = Some((exp, step.drone_cost, room.id.clone(), trial));
                }
            }
            let Some((_, cost, slot, mut trial)) = best else {
                break;
            };
            let slots = std::slice::from_ref(&slot);
            rules::settle_manufacture(
                &mut trial,
                Some(self.package),
                self.tick.formulas,
                slots,
                1,
                self.input_capacity,
                now,
            )?;
            result.state = trial;
            result.cost += cost;
            result.actions.extend([
                json!({"route":"/building/accelerateSolution","body":{"slotId":slot}}),
                collect_action(slots),
            ]);
        }
        Ok(result)
    }

    pub(super) fn drain_drones(
        &self,
        state: &mut PlayerState,
        now: i64,
        budget: i64,
    ) -> Result<Boost> {
        let mut tail = Boost::initial(state);
        while tail.cost < budget {
            let left = budget - tail.cost;
            let before = tail.state.get_i64(&["status", "gold"]).unwrap_or_default();
            let exp_only = self.options.drone_priority == DronePriority::ExperienceOnly;
            let mut trades = Vec::new();
            for room in self
                .rooms
                .iter()
                .filter(|r| r.kind == "TRADING" && !exp_only)
            {
                let Some(id) = tail
                    .state
                    .get_i64(&["building", "rooms", "TRADING", &room.id, "next", "order"])
                else {
                    continue;
                };
                let locked =
                    rules::ext::ext_get(&mut tail.state, &["building", "pendingTrade", &room.id])
                        .filter(|order| order["instId"].as_i64() == Some(id));
                if locked
                    .as_ref()
                    .is_some_and(|order| gold_order(&room.id, order).is_none())
                    || (locked.is_none()
                        && tail
                            .state
                            .get_str(&["building", "rooms", "TRADING", &room.id, "strategy"])
                            .as_deref()
                            == Some("O_DIAMOND"))
                {
                    continue;
                }
                let mut trial = tail.state.fork();
                let step = rules::accelerate_order(
                    &mut trial,
                    self.tick.trading,
                    &room.id,
                    id,
                    Some(left),
                    now,
                    Some(self.package),
                )?;
                if !step.applied || step.drone_cost <= 0 || step.drone_cost > left {
                    continue;
                }
                let actions = vec![json!({"route":"/building/accelerateOrder",
                    "body":{"slotId":room.id,"orderId":id,"cost":step.drone_cost}})];
                if let Some(mv) =
                    self.finish_boost(trial, now, before, step.drone_cost, actions, true)?
                {
                    trades.push(mv);
                }
            }
            if let Some(next) = trades.into_iter().max_by_key(Boost::score) {
                tail = tail.follow(next);
                continue;
            }
            let mut next = None;
            let per_drone = rules::manufact_reduce_time_unit(self.package);
            for room in self.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
                let mut trial = tail.state.fork();
                let Some(id) = current_formula(&mut trial, &room.id) else {
                    continue;
                };
                let Some(f) = self.formulas.get(&id).filter(|f| {
                    (if exp_only {
                        self.exp_items.contains_key(&f.item_id)
                    } else {
                        f.item_id == GOLD_BAR
                    }) && f.count > 0
                        && free_formula(f)
                }) else {
                    continue;
                };
                let progress = trial
                    .get_f64(&["building", "rooms", "MANUFACTURE", &room.id, "processPoint"])
                    .unwrap_or_default();
                let cost = (((f.cost_point as f64 - progress) / per_drone as f64).ceil() as i64)
                    .clamp(1, left);
                let step = rules::accelerate_solution(
                    &mut trial,
                    self.tick.formulas,
                    &room.id,
                    Some(cost),
                    per_drone,
                    now,
                )?;
                if !step.applied || step.drone_cost <= 0 || step.drone_cost > left {
                    continue;
                }
                let mut actions = vec![json!({"route":"/building/accelerateSolution",
                    "body":{"slotId":room.id,"cost":step.drone_cost}})];
                if step.produced > 0 {
                    let slots = std::slice::from_ref(&room.id);
                    rules::settle_manufacture(
                        &mut trial,
                        Some(self.package),
                        self.tick.formulas,
                        slots,
                        1,
                        self.input_capacity,
                        now,
                    )?;
                    actions.push(collect_action(slots));
                }
                next = if exp_only {
                    Some(Boost {
                        state: trial,
                        cost: step.drone_cost,
                        gain: 0,
                        actions,
                        deliveries: Vec::new(),
                    })
                } else {
                    self.finish_boost(trial, now, before, step.drone_cost, actions, true)?
                };
                if next.is_some() {
                    break;
                }
            }
            let Some(next) = next else {
                break;
            };
            tail = tail.follow(next);
        }
        Ok(tail)
    }
}
