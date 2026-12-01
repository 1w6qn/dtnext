//! 固定布局的基建收益规划，只在存档副本上调用现行规则。

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail, ensure};
use dtnext_data::Package;
use dtnext_rules as rules;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::building::{self, BuildingTickResources};
use super::persist::BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE;

const GOLD_BAR: &str = "3003";
const LMD: &str = "4001";
const LOW_MOOD: f64 = rules::FULL_AP as f64 / 3.0;

pub struct Options {
    pub start: Option<i64>,
    pub hours: i64,
    pub shift_hours: i64,
    pub beam: usize,
    pub branches: usize,
    pub refine_rounds: usize,
    pub gold_reserve: Option<i64>,
    pub max_drones: i64,
    pub boost_beam: usize,
    pub drain_natural_drones: bool,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Action {
    Assign(String, Vec<i64>),
    Formula(String, String),
    TradeGold(String),
}

impl Action {
    fn json(&self, input_capacity: i64) -> Value {
        match self {
            Self::Assign(slot, ids) => json!({
                "route": "/building/assignChar", "body": {"roomSlotId": slot, "charInstIdList": ids}
            }),
            Self::Formula(slot, id) => json!({
                "route": "/building/changeManufactureSolution",
                "body": {"roomSlotId": slot, "targetFormulaId": id, "solutionCount": input_capacity}
            }),
            Self::TradeGold(slot) => json!({
                "route": "/building/changeStrategy", "body": {"slotId": slot, "strategy": "O_GOLD"}
            }),
        }
    }
}

struct Room {
    id: String,
    kind: String,
    seats: usize,
    original_formula: Option<String>,
}

struct Model<'a> {
    package: &'a Package,
    formulas: BTreeMap<String, &'a rules::ManufactFormula>,
    tick: BuildingTickResources<'a>,
    rooms: Vec<Room>,
    shortlist: BTreeMap<String, Vec<(i64, usize)>>,
    gold_formula: String,
    reserve: i64,
    input_capacity: i64,
    boost_beam: usize,
    drain_natural_drones: bool,
}

struct Node {
    state: PlayerState,
    lmd: i64,
    bars: i64,
    orders: usize,
    changes: usize,
    drones: i64,
    recovered: i64,
    steps: Vec<Value>,
}

impl Node {
    fn fork(&self) -> Self {
        Self {
            state: self.state.fork(),
            lmd: self.lmd,
            bars: self.bars,
            orders: self.orders,
            changes: self.changes,
            drones: self.drones,
            recovered: self.recovered,
            steps: self.steps.clone(),
        }
    }

    fn order(&self) -> (i64, i64, std::cmp::Reverse<i64>, std::cmp::Reverse<usize>) {
        (
            self.lmd,
            self.bars,
            std::cmp::Reverse(self.drones),
            std::cmp::Reverse(self.changes),
        )
    }

    fn json(&self, hours: i64) -> Value {
        json!({
            "netLmd": self.lmd, "lmdPerDay": self.lmd as f64 * 24.0 / hours as f64,
            "endGoldBars": self.bars, "ordersDelivered": self.orders,
            "decisionActions": self.changes, "dronesSpent": self.drones,
            "naturalDronesRecovered": self.recovered, "shifts": self.steps
        })
    }
}

fn level(room: &Value) -> i64 {
    room["level"].as_i64().unwrap_or_default()
}

fn ids(room: &Value) -> Vec<i64> {
    room["charInstIds"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_i64().filter(|&n| n > 0).unwrap_or(-1))
        .collect()
}

fn room_ids(state: &mut PlayerState, slot: &str) -> Vec<i64> {
    state
        .get(&["building", "roomSlots", slot])
        .as_ref()
        .map(ids)
        .unwrap_or_default()
}

fn current_formula(state: &mut PlayerState, slot: &str) -> Option<String> {
    state
        .get_str(&["building", "rooms", "MANUFACTURE", slot, "formulaId"])
        .filter(|id| !id.is_empty())
}

fn free_formula(f: &rules::ManufactFormula) -> bool {
    f.costs.iter().all(|c| c.count <= 0)
}

impl Model<'_> {
    fn tick(&self, state: &mut PlayerState, ts: i64) -> Result<()> {
        building::tick_elapsed(
            state,
            self.tick,
            ts,
            BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE,
        )?;
        Ok(())
    }

    fn actions(&self, state: &mut PlayerState, limit: usize) -> Vec<Vec<Action>> {
        let seats: Vec<_> = self.rooms.iter().map(|r| room_ids(state, &r.id)).collect();
        let occupied: BTreeMap<_, _> = seats
            .iter()
            .enumerate()
            .flat_map(|(room, ids)| {
                ids.iter()
                    .enumerate()
                    .filter(|(_, id)| **id > 0)
                    .map(move |(seat, id)| (*id, (room, seat)))
            })
            .collect();
        let mut proposals = vec![vec![]];
        let strategies: Vec<_> = self
            .rooms
            .iter()
            .filter(|r| r.kind == "TRADING")
            .filter(|r| {
                state
                    .get_str(&["building", "rooms", "TRADING", &r.id, "strategy"])
                    .is_some_and(|strategy| strategy != "O_GOLD")
            })
            .map(|r| Action::TradeGold(r.id.clone()))
            .collect();
        if !strategies.is_empty() {
            proposals.push(strategies.clone());
        }
        let mut row: Vec<Vec<Vec<Action>>> = vec![Vec::new(); self.rooms.len()];
        let mut all_gold = Vec::new();
        let mut refreshed_all = Vec::new();
        let mut taken = BTreeSet::new();
        for (index, r) in self.rooms.iter().enumerate() {
            if r.kind == "MANUFACTURE" {
                let current = current_formula(state, &r.id);
                let active =
                    state.get_i64(&["building", "rooms", "MANUFACTURE", &r.id, "state"]) == Some(1);
                if !active || current.as_deref() != Some(&self.gold_formula) {
                    let action = Action::Formula(r.id.clone(), self.gold_formula.clone());
                    row[index].push(vec![action.clone()]);
                    all_gold.push(action);
                } else if let Some(id) = &r.original_formula {
                    if id != &self.gold_formula {
                        row[index].push(vec![Action::Formula(r.id.clone(), id.clone())]);
                    }
                }
            }
            if seats[index].len() > r.seats {
                // 不把旧档的异常超编当成可应用的换班方案。
                continue;
            }
            let mut team = seats[index].clone();
            team.resize(r.seats, -1);
            let mut ranked: Vec<_> = self
                .shortlist
                .get(&r.kind)
                .into_iter()
                .flatten()
                .map(|&(id, skill_count)| {
                    let ap = state
                        .get_f64(&["building", "chars", &id.to_string(), "ap"])
                        .unwrap_or(0.0);
                    let priority = if r.kind == "DORMITORY" {
                        (ap < rules::FULL_AP as f64, skill_count, -(ap as i64))
                    } else {
                        (ap > 0.0, skill_count, ap as i64)
                    };
                    (std::cmp::Reverse(priority), id)
                })
                .collect();
            ranked.sort_unstable();
            let mut fresh = team.clone();
            let mut free = ranked
                .iter()
                .map(|&(_, id)| id)
                .filter(|id| !occupied.contains_key(id));
            if r.kind != "DORMITORY" {
                for place in &mut fresh {
                    let low_mood = *place < 0
                        || state
                            .get_f64(&["building", "chars", &place.to_string(), "ap"])
                            .unwrap_or(0.0)
                            < LOW_MOOD;
                    if low_mood {
                        if let Some(id) = free.find(|id| !taken.contains(id)) {
                            *place = id;
                        }
                    }
                }
                if fresh != team {
                    let assigned = Action::Assign(r.id.clone(), fresh.clone());
                    row[index].push(vec![assigned.clone()]);
                    refreshed_all.push(assigned);
                    taken.extend(fresh.into_iter().filter(|id| *id > 0));
                }
            }
            let mut positions: Vec<_> = (0..team.len()).collect();
            positions.sort_by_key(|&pos| {
                let id = team[pos];
                (
                    id > 0,
                    state
                        .get_f64(&["building", "chars", &id.to_string(), "ap"])
                        .unwrap_or(0.0) as i64,
                    pos,
                )
            });
            for &(_, id) in ranked.iter().take(12) {
                if team.contains(&id) {
                    continue;
                }
                for &pos in positions.iter().take(2) {
                    let old = team[pos];
                    let mut updated = team.clone();
                    updated[pos] = id;
                    let mut actions = vec![Action::Assign(r.id.clone(), updated)];
                    if let Some(&(source, seat)) = occupied.get(&id) {
                        let other = &self.rooms[source];
                        if seats[source].len() > other.seats {
                            continue;
                        }
                        let mut other_ids = seats[source].clone();
                        other_ids[seat] = old;
                        actions.push(Action::Assign(other.id.clone(), other_ids));
                    }
                    row[index].push(actions);
                }
            }
            if r.kind == "TRADING" && team.len() >= 2 && team[0] > 0 && team[1] > 0 {
                team.swap(0, 1);
                row[index].push(vec![Action::Assign(r.id.clone(), team)]);
            }
        }
        if !all_gold.is_empty() {
            proposals.push(all_gold.clone());
        }
        if !strategies.is_empty() && !all_gold.is_empty() {
            proposals.push(strategies.iter().chain(&all_gold).cloned().collect());
        }
        if !refreshed_all.is_empty() {
            proposals.push(refreshed_all.clone());
            if !all_gold.is_empty() || !strategies.is_empty() {
                proposals.push(
                    strategies
                        .into_iter()
                        .chain(all_gold)
                        .chain(refreshed_all)
                        .collect(),
                );
            }
        }
        let mut seen: BTreeSet<_> = proposals.iter().cloned().collect();
        // 各房间轮流取一个候选，不让操作者最多的房间吃光搜索预算。
        for rank in 0..row.iter().map(Vec::len).max().unwrap_or_default() {
            for options in &row {
                if proposals.len() >= limit {
                    proposals.truncate(limit);
                    return proposals;
                }
                if let Some(option) = options.get(rank) {
                    if seen.insert(option.clone()) {
                        proposals.push(option.clone());
                    }
                }
            }
        }
        proposals.truncate(limit);
        proposals
    }

    fn gold_orders(&self, state: &mut PlayerState) -> Vec<GoldOrder> {
        let mut result = Vec::new();
        for r in self.rooms.iter().filter(|r| r.kind == "TRADING") {
            let stock = state
                .get(&["building", "rooms", "TRADING", &r.id, "stock"])
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default();
            result.extend(stock.iter().filter_map(|order| gold_order(&r.id, order)));
        }
        result
    }

    fn deliver(&self, state: &mut PlayerState, end: i64) -> Result<Vec<Value>> {
        let available = state.inventory_count(GOLD_BAR).saturating_sub(self.reserve);
        let orders = self.gold_orders(state);
        let mut deliveries = Vec::new();
        for choice in best_deliveries(&orders, available) {
            let order = &orders[choice];
            let outcome =
                rules::delivery_order(state, Some(self.package), end, &order.slot, Some(order.id))?;
            if outcome.delivered {
                rules::recompute_char_scales_at(state, Some(self.package), end)?;
                rules::refresh_trading_timeline(
                    state,
                    self.tick.trading,
                    std::slice::from_ref(&order.slot),
                    end,
                )?;
                deliveries.push(
                    json!({"slotId": order.slot, "orderId": order.id, "goldBars": order.cost,
                    "lmd": outcome.gains.iter().filter(|g| g.id == LMD && g.ty == "GOLD")
                        .map(|g| g.count).sum::<i64>()}),
                );
            }
        }
        Ok(deliveries)
    }

    /// 尝试可立即完工的加速；深搜可先补赤金或把待交订单做完，再由后续动作兑现。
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
        let available = state.inventory_count(GOLD_BAR).saturating_sub(self.reserve);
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

    fn boost_plan(&self, state: &PlayerState, now: i64, budget: i64) -> Result<Boost> {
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
    fn drain_drones(&self, state: &mut PlayerState, now: i64, budget: i64) -> Result<Boost> {
        let mut tail = Boost::initial(state);
        while tail.cost < budget {
            let left = budget - tail.cost;
            let before = tail.state.get_i64(&["status", "gold"]).unwrap_or_default();
            let mut trades = Vec::new();
            for room in self.rooms.iter().filter(|r| r.kind == "TRADING") {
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
                let Some(f) = self
                    .formulas
                    .get(&id)
                    .filter(|f| f.item_id == GOLD_BAR && f.count > 0 && free_formula(f))
                else {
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
                next = self.finish_boost(trial, now, before, step.drone_cost, actions, true)?;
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

    fn apply_actions(
        &self,
        state: &mut PlayerState,
        actions: &[Action],
        start: i64,
    ) -> Result<Option<Vec<Value>>> {
        let mut applied = Vec::new();
        for action in actions {
            let changed = match action {
                Action::Assign(slot, ids) => {
                    let outcome = rules::assign_char(state, Some(self.package), start, slot, ids)?;
                    if outcome.reject.is_some() {
                        return Ok(None);
                    }
                    outcome.changed
                }
                Action::Formula(slot, id) => {
                    let outcome = rules::change_manufacture_solution(
                        state,
                        self.tick.formulas,
                        slot,
                        id,
                        self.input_capacity,
                        self.input_capacity,
                        start,
                    )?;
                    if !outcome.accepted {
                        return Ok(None);
                    }
                    rules::recompute_char_scales_at(state, Some(self.package), start)?;
                    true
                }
                Action::TradeGold(slot) => rules::change_strategy(state, slot, "O_GOLD")?.changed,
            };
            if changed {
                applied.push(action.json(self.input_capacity));
            }
        }
        Ok(Some(applied))
    }

    // 在一个班次开始前组合多个房间的改动；候选仍从同一份班初存档重新执行。
    fn search_shift(
        &self,
        mut parent: Node,
        start: i64,
        end: i64,
        options: &Options,
        evaluated: &mut usize,
    ) -> Result<Vec<Node>> {
        let mut seen = BTreeSet::new();
        let mut plans = self.actions(&mut parent.state, options.branches);
        let mut finalists = Vec::new();
        for round in 0..=options.refine_rounds {
            let mut next = Vec::new();
            for plan in plans {
                if !seen.insert(plan.clone()) {
                    continue;
                }
                *evaluated += 1;
                if let Some(scored) =
                    self.evaluate(&parent, &plan, start, end, options.max_drones)?
                {
                    next.push((plan, scored));
                }
            }
            if next.is_empty() {
                break;
            }
            finalists.extend(next);
            finalists.sort_by_key(|(_, node)| {
                (
                    std::cmp::Reverse(node.lmd),
                    node.drones,
                    node.changes,
                    std::cmp::Reverse(node.bars),
                )
            });
            finalists.truncate(options.beam.max(3));
            if round == options.refine_rounds {
                break;
            }
            plans = Vec::new();
            for (prefix, _) in finalists.iter().take(3) {
                let mut start_state = parent.state.fork();
                if self
                    .apply_actions(&mut start_state, prefix, start)?
                    .is_none()
                {
                    continue;
                }
                for extra in self.actions(&mut start_state, options.branches.min(32)) {
                    if extra.is_empty() {
                        continue;
                    }
                    let mut combined = prefix.clone();
                    combined.extend(extra);
                    plans.push(combined);
                }
            }
        }
        Ok(finalists.into_iter().map(|(_, node)| node).collect())
    }

    fn evaluate(
        &self,
        parent: &Node,
        actions: &[Action],
        start: i64,
        end: i64,
        drone_budget: i64,
    ) -> Result<Option<Node>> {
        let mut next = parent.fork();
        let state = &mut next.state;
        let before = state.get_i64(&["status", "gold"]).unwrap_or_default();
        let Some(applied) = self.apply_actions(state, actions, start)? else {
            return Ok(None);
        };
        let before_tick = drone_balance(state);
        self.tick(state, end)?;
        let recovered = drone_balance(state).saturating_sub(before_tick).max(0);
        next.recovered = next.recovered.saturating_add(recovered);

        let collect: Vec<_> = self
            .rooms
            .iter()
            .filter(|r| r.kind == "MANUFACTURE")
            .filter(|room| {
                current_formula(state, &room.id).is_some_and(|id| {
                    self.formulas
                        .get(&id)
                        .is_some_and(|f| f.item_id == GOLD_BAR)
                })
            })
            .map(|r| r.id.clone())
            .collect();
        if !collect.is_empty() {
            rules::settle_manufacture(
                state,
                Some(self.package),
                self.tick.formulas,
                &collect,
                1,
                self.input_capacity,
                end,
            )?;
        }
        let mut end_ops = Vec::new();
        if !collect.is_empty() {
            end_ops.push(collect_action(&collect));
        }
        let mut deliveries = self.deliver(state, end)?;
        end_ops.extend(deliveries.iter().map(delivery_action));
        let available = (drone_budget - next.drones).min(
            state
                .get_i64(&["building", "status", "labor", "value"])
                .unwrap_or_default(),
        );
        let mut used = 0;
        if available > 0 {
            let boost = self.boost_plan(state, end, available)?;
            *state = boost.state;
            used = boost.cost;
            end_ops.extend(boost.actions);
            deliveries.extend(boost.deliveries);
        }
        if self.drain_natural_drones && drone_budget > 0 && available > used {
            let tail = self.drain_drones(state, end, available - used)?;
            *state = tail.state;
            used += tail.cost;
            end_ops.extend(tail.actions);
            deliveries.extend(tail.deliveries);
        }
        next.drones += used;
        let drones_left = drone_balance(state);
        let delta = state
            .get_i64(&["status", "gold"])
            .unwrap_or_default()
            .saturating_sub(before);
        next.lmd = next.lmd.saturating_add(delta);
        next.bars = state.inventory_count(GOLD_BAR);
        if next.bars < self.reserve {
            return Ok(None);
        }
        next.orders += deliveries.len();
        next.changes += applied.len();
        next.steps.push(
            json!({"from": start, "through": end, "netLmd": delta, "goldBars": next.bars,
            "actionsAtStart": applied, "operationsAtEnd": end_ops, "deliverAtEnd": deliveries, "dronesSpent": used,
            "naturalDronesRecovered": recovered, "dronesLeft": drones_left}),
        );
        Ok(Some(next))
    }
}

const MAX_BOOST_STEPS: usize = 8;

struct Boost {
    state: PlayerState,
    cost: i64,
    gain: i64,
    actions: Vec<Value>,
    deliveries: Vec<Value>,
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

fn drone_balance(state: &mut PlayerState) -> i64 {
    state
        .get_i64(&["building", "status", "labor", "value"])
        .unwrap_or_default()
}

fn collect_action(slots: &[String]) -> Value {
    json!({"route":"/building/settleManufacture",
        "body":{"roomSlotIdList":slots,"supplement":1}})
}

fn delivery_action(result: &Value) -> Value {
    json!({"route":"/building/deliveryOrder","body":{"slotId":result["slotId"],"orderId":result["orderId"]}})
}

struct GoldOrder {
    slot: String,
    id: i64,
    cost: i64,
    lmd: i64,
}

fn gold_order(slot: &str, order: &Value) -> Option<GoldOrder> {
    let id = order["instId"].as_i64()?;
    if order["gain"]["id"].as_str() != Some(LMD) || order["gain"]["type"].as_str() != Some("GOLD") {
        return None;
    }
    let lmd = order["gain"]["count"].as_i64().filter(|&n| n > 0)?;
    let mut cost = 0i64;
    for item in order["delivery"].as_array().into_iter().flatten() {
        if item["id"].as_str() != Some(GOLD_BAR)
            || !matches!(item["type"].as_str(), None | Some("MATERIAL"))
        {
            return None;
        }
        cost = cost.saturating_add(item["count"].as_i64().unwrap_or(1).max(0));
    }
    Some(GoldOrder {
        slot: slot.into(),
        id,
        cost,
        lmd,
    })
}

/// 当前可交订单的 0/1 背包；同值少用赤金，保留原有交单顺序。
fn best_deliveries(orders: &[GoldOrder], available: i64) -> Vec<usize> {
    let total = orders.iter().fold(0i64, |n, o| n.saturating_add(o.cost));
    if total <= available {
        return (0..orders.len()).collect();
    }
    // 正常贸易库存远小于此预算；坏档也不能让背包无限膨胀。
    let limit = available.clamp(0, 4096);
    let mut states = BTreeMap::from([(0i64, (0i64, Vec::<usize>::new()))]);
    for (i, order) in orders.iter().enumerate() {
        if order.cost > limit {
            continue;
        }
        let prior = states.clone();
        for (cost, (lmd, mut chosen)) in prior {
            let next = cost + order.cost;
            if next > limit {
                continue;
            }
            let gain = lmd.saturating_add(order.lmd);
            if states.get(&next).is_none_or(|old| gain > old.0) {
                chosen.push(i);
                states.insert(next, (gain, chosen));
            }
        }
    }
    states
        .into_iter()
        .max_by_key(|(cost, (lmd, _))| (*lmd, std::cmp::Reverse(*cost)))
        .map(|(_, (_, chosen))| chosen)
        .unwrap_or_default()
}

/// 输入存档不写回；保持 UID 和已定稿订单，从与线上相同的业务时间线评分。
pub fn solve(snapshot: &PlayerState, package: &Package, options: Options) -> Result<Value> {
    ensure!(
        (1..=168).contains(&options.hours) && (1..=24).contains(&options.shift_hours),
        "hours must be 1..=168 and shift-hours 1..=24"
    );
    ensure!(
        (1..=12).contains(&options.beam) && (2..=96).contains(&options.branches),
        "beam must be 1..=12 and branches 2..=96"
    );
    ensure!(options.refine_rounds <= 6, "refine-rounds must be 0..=6");
    ensure!(
        (1..=8).contains(&options.boost_beam),
        "boost-beam must be 1..=8"
    );
    let mut state = snapshot.fork();
    ensure!(
        state.contains(&["building"]) && state.get_str(&["status", "uid"]).is_some(),
        "snapshot needs building state and status.uid"
    );
    let clock = rules::accrue::building_clock(&mut state);
    let Some(start) = options
        .start
        .or(clock)
        .or_else(|| state.get_i64(&["status", "lastRefreshTs"]))
    else {
        bail!("no saved business clock; supply --start-ts");
    };
    ensure!(
        start > 0 && clock.is_none_or(|saved| start >= saved),
        "start predates the saved building clock"
    );
    let finish = start
        .checked_add(options.hours * 3600)
        .ok_or_else(|| anyhow::anyhow!("time overflow"))?;
    let formulas = rules::load_manufact_formulas(package);
    let constants = rules::accrue::load_building_constants(package);
    let trading = rules::load_trading_constants(package);
    let clue = rules::clue::load_clue_constants(package);
    let tick = BuildingTickResources {
        formulas: &formulas,
        constants: &constants,
        trading: &trading,
        clue: &clue,
        package: Some(package),
    };
    building::tick_elapsed(
        &mut state,
        tick,
        start,
        BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE,
    )?;
    let opening_drones = drone_balance(&mut state);
    let mut options = options;
    if options.drain_natural_drones {
        ensure!(
            options.max_drones == 0,
            "drain-natural-drones cannot be combined with max-drones"
        );
        ensure!(
            state.contains(&["building", "status", "labor", "value"]),
            "snapshot needs a drone inventory"
        );
        // 从空槽开始，只使用规划区间内实际恢复的无人机。
        state.set_i64(&["building", "status", "labor", "value"], 0)?;
        rules::ext::ext_remove(&mut state, &["building", "laborProgress"])?;
        options.max_drones = i64::MAX;
    }
    let plan_drones = drone_balance(&mut state);
    let gold_formula = formulas
        .values()
        .filter(|f| {
            f.item_id == GOLD_BAR
                && free_formula(f)
                && f.cost_point > 0
                && f.count > 0
                && rules::formula_unlock::requirements_satisfied(
                    &mut state,
                    &f.require_rooms,
                    &f.require_stages,
                )
        })
        .min_by(|a, b| a.formula_id.cmp(&b.formula_id))
        .map(|f| f.formula_id.clone())
        .ok_or_else(|| anyhow::anyhow!("no unlocked free gold bar formula"))?;
    let slots = state
        .get(&["building", "roomSlots"])
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let mut rooms = Vec::new();
    let mut locked = BTreeSet::new();
    for (id, slot) in slots {
        let kind = slot["roomId"].as_str().unwrap_or_default();
        let capacity = rules::room_capacity(package, kind, level(&slot)).unwrap_or(0);
        if slot["state"].as_i64() == Some(2)
            && (1..=12).contains(&capacity)
            && matches!(kind, "MANUFACTURE" | "TRADING" | "CONTROL" | "DORMITORY")
            && ids(&slot).len() <= capacity as usize
        {
            let original_formula = current_formula(&mut state, &id)
                .filter(|f| formulas.get(f).is_some_and(free_formula));
            rooms.push(Room {
                id,
                kind: kind.to_owned(),
                seats: capacity as usize,
                original_formula,
            });
        } else {
            locked.extend(ids(&slot).into_iter().filter(|&id| id > 0));
        }
    }
    rooms.sort_by(|a, b| a.id.cmp(&b.id));
    ensure!(
        rooms.iter().any(|r| r.kind == "TRADING") && rooms.iter().any(|r| r.kind == "MANUFACTURE"),
        "no eligible finished trade/manufacturing rooms"
    );
    let mut shortlist = BTreeMap::<String, Vec<(i64, usize)>>::new();
    for key in state
        .object_keys(&["building", "chars"])
        .unwrap_or_default()
    {
        let Ok(id) = key.parse::<i64>() else { continue };
        if locked.contains(&id) || id <= 0 {
            continue;
        }
        let Some(op) = state.get(&["troop", "chars", &key]) else {
            continue;
        };
        let Some(char_id) = op["charId"].as_str() else {
            continue;
        };
        for kind in ["MANUFACTURE", "TRADING", "CONTROL", "DORMITORY"] {
            let skills = rules::building_skills::active_buffs(
                package,
                char_id,
                level(&op),
                op["evolvePhase"].as_i64().unwrap_or_default(),
                kind,
                false,
            )
            .len();
            shortlist.entry(kind.into()).or_default().push((id, skills));
        }
    }
    let starting_bars = state.inventory_count(GOLD_BAR).max(0);
    let reserve = options.gold_reserve.unwrap_or(starting_bars);
    ensure!(
        (0..=starting_bars).contains(&reserve),
        "gold-reserve must be between 0 and opening gold"
    );
    ensure!(
        options.drain_natural_drones || (0..=2000).contains(&options.max_drones),
        "max-drones must be 0..=2000"
    );
    let model = Model {
        package,
        formulas: formulas.iter().map(|(id, f)| (id.clone(), f)).collect(),
        tick,
        rooms,
        shortlist,
        gold_formula,
        reserve,
        input_capacity: rules::manufact_input_capacity(package),
        boost_beam: options.boost_beam,
        drain_natural_drones: options.drain_natural_drones,
    };
    let mut baseline = Node {
        state,
        lmd: 0,
        bars: starting_bars,
        orders: 0,
        changes: 0,
        drones: 0,
        recovered: 0,
        steps: Vec::new(),
    };
    let mut frontier = vec![baseline.fork()];
    let mut evaluated = 0;
    let mut now = start;
    while now < finish {
        let end = now.saturating_add(options.shift_hours * 3600).min(finish);
        baseline = model
            .evaluate(&baseline, &[], now, end, 0)?
            .ok_or_else(|| {
                anyhow::anyhow!("existing assignment violates the opening gold reserve")
            })?;
        let mut candidates = Vec::new();
        if options.refine_rounds == 0 {
            for mut parent in frontier {
                for actions in model.actions(&mut parent.state, options.branches) {
                    evaluated += 1;
                    if let Some(child) =
                        model.evaluate(&parent, &actions, now, end, options.max_drones)?
                    {
                        candidates.push(child);
                    }
                }
            }
        } else {
            for parent in frontier {
                candidates.extend(model.search_shift(
                    parent,
                    now,
                    end,
                    &options,
                    &mut evaluated,
                )?);
            }
        }
        // 每轮保留原排班作为候选；相同收益和同一轨迹不重复占宽度。
        if !options.drain_natural_drones || candidates.is_empty() {
            candidates.push(baseline.fork());
        }
        if end == finish {
            candidates.sort_by_key(|n| {
                (
                    std::cmp::Reverse(n.lmd),
                    n.drones,
                    n.changes,
                    std::cmp::Reverse(n.bars),
                )
            });
        } else {
            candidates.sort_by_key(|node| std::cmp::Reverse(node.order()));
        }
        let mut seen = BTreeSet::new();
        candidates.retain(|node| {
            seen.insert(
                node.steps
                    .iter()
                    .map(|step| {
                        (
                            step["actionsAtStart"].to_string(),
                            step["operationsAtEnd"].to_string(),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        });
        candidates.truncate(options.beam);
        frontier = candidates;
        now = end;
    }
    let best = &frontier[0];
    Ok(json!({
        "method": "bounded_beam_real_rules", "provenOptimal": false,
        "startTs": start, "endTs": finish, "shiftHours": options.shift_hours,
        "contentHash": package.content_hash,
        "evaluatedCandidates": evaluated, "openingGoldBars": starting_bars, "openingGoldReserve": reserve,
        "maxDrones": (!options.drain_natural_drones).then_some(options.max_drones), "refineRounds": options.refine_rounds,
        "boostBeam": options.boost_beam,
        "drainNaturalDrones": options.drain_natural_drones,
        "snapshotOpeningDrones": opening_drones, "planOpeningDrones": plan_drones,
        "goldFormulaId": model.gold_formula,
        "baseline": baseline.json(options.hours), "best": best.json(options.hours),
        "improvementLmd": best.lmd.saturating_sub(baseline.lmd)
    }))
}
