//! 固定布局的基建收益规划，只在存档副本上调用现行规则。

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail, ensure};
use dtnext_data::Package;
use dtnext_rules as rules;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::building::{self, BuildingTickResources};
use super::persist::BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE;

mod orundum;
pub use orundum::OrundumPlan;
mod schedule;
use schedule::Shift;
pub use schedule::{VisitInterval, VisitSchedule, Weekday, WeeklyVisits};

const GOLD_BAR: &str = "3003";
const LMD: &str = "4001";
const LOW_MOOD: f64 = rules::FULL_AP as f64 / 3.0;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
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
    pub shift_pattern: Vec<i64>,
    pub visit_schedule: Option<VisitSchedule>,
    pub objective: Objective,
    pub lmd_weight: i64,
    pub exp_weight: i64,
    pub min_lmd: i64,
    pub min_exp: i64,
    pub end_gold_reserve: Option<i64>,
    pub max_drones_per_shift: Option<i64>,
    pub drone_priority: DronePriority,
    pub default_production: Option<Production>,
    pub room_production: BTreeMap<String, Production>,
    pub change_staff: bool,
    pub locked_rooms: BTreeSet<String>,
    pub max_staff_rooms_per_shift: Option<usize>,
    pub orundum: Option<OrundumPlan>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            start: None,
            hours: 48,
            shift_hours: 8,
            beam: 4,
            branches: 24,
            refine_rounds: 0,
            gold_reserve: None,
            max_drones: 0,
            boost_beam: 3,
            drain_natural_drones: false,
            shift_pattern: Vec::new(),
            visit_schedule: None,
            objective: Objective::Lmd,
            lmd_weight: 1,
            exp_weight: 1,
            min_lmd: 0,
            min_exp: 0,
            end_gold_reserve: None,
            max_drones_per_shift: None,
            drone_priority: DronePriority::TradeFirst,
            default_production: None,
            room_production: BTreeMap::new(),
            change_staff: true,
            locked_rooms: BTreeSet::new(),
            max_staff_rooms_per_shift: None,
            orundum: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Objective {
    #[default]
    Lmd,
    Experience,
    Balanced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DronePriority {
    TradeFirst,
    ExperienceFirst,
    ExperienceOnly,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Production {
    Mode(ProductionMode),
    Formula(ExactFormula),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExactFormula {
    pub formula: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductionMode {
    Keep,
    Gold,
    Experience,
    Auto,
}

#[derive(Default)]
struct RoomProduction {
    options: Vec<String>,
    mandatory: Option<String>,
    enabled: bool,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Action {
    Assign(String, Vec<i64>),
    Formula(String, String, Option<i64>),
    TradeGold(String),
    TradeOrundum(String),
}

impl Action {
    fn json(&self, input_capacity: i64) -> Value {
        match self {
            Self::Assign(slot, ids) => json!({
                "route": "/building/assignChar", "body": {"roomSlotId": slot, "charInstIdList": ids}
            }),
            Self::Formula(slot, id, count) => json!({
                "route": "/building/changeManufactureSolution",
                "body": {"roomSlotId": slot, "targetFormulaId": id, "solutionCount": count.unwrap_or(input_capacity)}
            }),
            Self::TradeGold(slot) => json!({
                "route": "/building/changeStrategy", "body": {"slotId": slot, "strategy": "O_GOLD"}
            }),
            Self::TradeOrundum(slot) => json!({
                "route": "/building/changeStrategy", "body": {"slotId": slot, "strategy": "O_DIAMOND"}
            }),
        }
    }
}

struct Room {
    id: String,
    kind: String,
    seats: usize,
    production: RoomProduction,
    auto_assignment: bool,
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
    options: &'a Options,
    exp_items: BTreeMap<String, i64>,
}

struct Node {
    state: PlayerState,
    lmd: i64,
    exp: i64,
    orundum: i64,
    orundum_materials_spent: BTreeMap<String, i64>,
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
            exp: self.exp,
            orundum: self.orundum,
            orundum_materials_spent: self.orundum_materials_spent.clone(),
            bars: self.bars,
            orders: self.orders,
            changes: self.changes,
            drones: self.drones,
            recovered: self.recovered,
            steps: self.steps.clone(),
        }
    }

    fn json(&self, hours: i64) -> Value {
        json!({
            "netLmd": self.lmd, "lmdPerDay": self.lmd as f64 * 24.0 / hours as f64,
            "netExp": self.exp, "expPerDay": self.exp as f64 * 24.0 / hours as f64,
            "netOrundum": self.orundum, "orundumMaterialsSpent": self.orundum_materials_spent,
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
    fn experience(&self, state: &mut PlayerState) -> i64 {
        self.exp_items
            .iter()
            .map(|(id, exp)| state.inventory_count(id).saturating_mul(*exp))
            .fold(0_i64, i64::saturating_add)
    }

    fn rank(&self, node: &Node, terminal: bool) -> (i128, i64, i64, i64, i128, i64, i128) {
        let legacy = self.options.objective == Objective::Lmd && self.options.min_exp == 0;
        let (main, secondary, tertiary) = match self.options.objective {
            Objective::Lmd => (i128::from(node.lmd), if legacy { 0 } else { node.exp }, 0),
            Objective::Experience => (i128::from(node.exp), node.lmd, 0),
            Objective::Balanced => (
                i128::from(node.lmd) * i128::from(self.options.lmd_weight)
                    + i128::from(node.exp) * i128::from(self.options.exp_weight),
                node.lmd,
                node.exp,
            ),
        };
        // 相同目标收益时，仍优先缩小最低收益缺口。
        let remaining = if terminal {
            0
        } else {
            -i128::from(self.options.min_exp.saturating_sub(node.exp).max(0))
                - i128::from(self.options.min_lmd.saturating_sub(node.lmd).max(0))
        };
        if terminal {
            (
                main,
                secondary,
                tertiary,
                -node.drones,
                -(node.changes as i128),
                node.bars,
                0,
            )
        } else {
            (
                main,
                secondary,
                tertiary,
                node.bars,
                remaining,
                -node.drones,
                -(node.changes as i128),
            )
        }
    }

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
                self.options
                    .orundum
                    .as_ref()
                    .is_none_or(|o| o.trade_slot != r.id)
            })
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
            if r.kind == "MANUFACTURE" && r.production.mandatory.is_none() {
                let current = current_formula(state, &r.id);
                let active =
                    state.get_i64(&["building", "rooms", "MANUFACTURE", &r.id, "state"]) == Some(1);
                for (choice, recipe) in r.production.options.iter().enumerate() {
                    if active && current.as_ref() == Some(recipe)
                        || !r.production.enabled
                            && choice > 0
                            && (!active || current.as_ref() != r.production.options.first())
                    {
                        continue;
                    }
                    let action = Action::Formula(r.id.clone(), recipe.clone(), None);
                    row[index].push(vec![action.clone()]);
                    if choice == 0 {
                        all_gold.push(action);
                    }
                }
            }
            if !r.auto_assignment || self.options.max_staff_rooms_per_shift == Some(0) {
                continue;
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
                    if self
                        .options
                        .max_staff_rooms_per_shift
                        .is_none_or(|cap| refreshed_all.len() < cap)
                    {
                        refreshed_all.push(assigned);
                        taken.extend(fresh.into_iter().filter(|id| *id > 0));
                    }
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
                        if !other.auto_assignment
                            || seats[source].len() > other.seats
                            || self.options.max_staff_rooms_per_shift == Some(1)
                        {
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
        // 混产既要比较同期开多个经验线，也要保留逐房的混合候选。
        let mut alternate = Vec::new();
        for r in &self.rooms {
            if r.production.enabled && r.production.mandatory.is_none() {
                if let Some(recipe) = r.production.options.get(1) {
                    if current_formula(state, &r.id).as_ref() != Some(recipe) {
                        alternate.push(Action::Formula(r.id.clone(), recipe.clone(), None));
                    }
                }
            }
        }
        if !alternate.is_empty() {
            proposals.push(alternate);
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
    fn boost_experience(&self, state: &PlayerState, now: i64, budget: i64) -> Result<Boost> {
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

    fn drain_drones(&self, state: &mut PlayerState, now: i64, budget: i64) -> Result<Boost> {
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

    fn staff_rosters(state: &mut PlayerState) -> BTreeMap<String, Vec<i64>> {
        state
            .object_keys(&["building", "roomSlots"])
            .unwrap_or_default()
            .into_iter()
            .map(|slot| {
                let mut roster = room_ids(state, &slot);
                // 追加空位不算换人；岗位顺序仍要比较。
                while roster.last() == Some(&-1) {
                    roster.pop();
                }
                (slot, roster)
            })
            .collect()
    }

    fn apply_actions(
        &self,
        state: &mut PlayerState,
        actions: &[Action],
        start: i64,
    ) -> Result<Option<(Vec<Value>, usize)>> {
        let mut staff_rooms = BTreeSet::new();
        let mut applied = Vec::new();
        for action in actions {
            let before = matches!(action, Action::Assign(..)).then(|| Self::staff_rosters(state));
            let changed = match action {
                Action::Assign(slot, ids) => {
                    let outcome = rules::assign_char(state, Some(self.package), start, slot, ids)?;
                    if outcome.reject.is_some() {
                        return Ok(None);
                    }
                    outcome.changed
                }
                Action::Formula(slot, id, count) => {
                    let outcome = rules::change_manufacture_solution(
                        state,
                        self.tick.formulas,
                        slot,
                        id,
                        count.unwrap_or(self.input_capacity),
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
                Action::TradeOrundum(slot) => {
                    let outcome = rules::change_sale_solution(
                        state,
                        self.tick.trading,
                        slot,
                        Some("O_DIAMOND"),
                        None,
                    )?;
                    if !outcome.room_found || outcome.strategy_locked {
                        return Ok(None);
                    }
                    outcome.changed
                }
            };
            if changed {
                applied.push(action.json(self.input_capacity));
                if let Some(before) = before {
                    let after = Self::staff_rosters(state);
                    staff_rooms.extend(
                        before
                            .into_iter()
                            .filter(|(slot, roster)| after.get(slot) != Some(roster))
                            .map(|(slot, _)| slot),
                    );
                    if self
                        .options
                        .max_staff_rooms_per_shift
                        .is_some_and(|cap| staff_rooms.len() > cap)
                    {
                        return Ok(None);
                    }
                }
            }
        }
        Ok(Some((applied, staff_rooms.len())))
    }

    // 在一个班次开始前组合多个房间的改动；候选仍从同一份班初存档重新执行。
    fn search_shift(
        &self,
        mut parent: Node,
        shift: Shift,
        options: &Options,
        evaluated: &mut usize,
        orundum_active: Option<bool>,
    ) -> Result<Vec<Node>> {
        let budget = if options.drain_natural_drones {
            i64::MAX
        } else {
            options.max_drones
        };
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
                    self.evaluate(&parent, &plan, shift, budget, true, orundum_active)?
                {
                    next.push((plan, scored));
                }
            }
            if next.is_empty() {
                break;
            }
            finalists.extend(next);
            finalists.sort_by_key(|(_, node)| {
                let progress = self
                    .options
                    .orundum
                    .as_ref()
                    .filter(|_| orundum_active == Some(true))
                    .map_or(0, |o| node.orundum.min(o.min));
                (
                    std::cmp::Reverse(progress),
                    std::cmp::Reverse(self.rank(node, true)),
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
                    .apply_actions(&mut start_state, prefix, shift.start)?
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
        shift: Shift,
        drone_budget: i64,
        enforce_production: bool,
        orundum_active: Option<bool>,
    ) -> Result<Option<Node>> {
        let Shift {
            start,
            end,
            visit_at_start,
            visit_at_end,
        } = shift;
        debug_assert!(shift.can_plan() || (actions.is_empty() && orundum_active.is_none()));
        let manage_orundum = enforce_production && self.options.orundum.is_some();
        let mut next = parent.fork();
        let state = &mut next.state;
        let before = state.get_i64(&["status", "gold"]).unwrap_or_default();
        let exp_before = self.experience(state);
        let orundum_before = orundum::balance(state);
        let orundum_inputs = self
            .options
            .orundum
            .as_ref()
            .filter(|_| manage_orundum && visit_at_end)
            .map(|plan| {
                self.formulas[&plan.formula]
                    .costs
                    .iter()
                    .filter(|cost| cost.count > 0 && cost.ty != "GOLD")
                    .map(|cost| (cost.id.as_str(), state.inventory_count(&cost.id)))
                    .collect::<BTreeMap<_, _>>()
            })
            .unwrap_or_default();
        let mut required = Vec::new();
        if enforce_production && shift.can_plan() {
            for room in &self.rooms {
                if let Some(recipe) = &room.production.mandatory {
                    let active =
                        state.get_i64(&["building", "rooms", "MANUFACTURE", &room.id, "state"])
                            == Some(1);
                    if !active || current_formula(state, &room.id).as_ref() != Some(recipe) {
                        required.push(Action::Formula(room.id.clone(), recipe.clone(), None));
                    }
                }
            }
        }
        if let Some(active) = orundum_active {
            self.orundum_start_actions(
                state,
                active,
                &parent.orundum_materials_spent,
                &mut required,
            );
        }
        required.extend_from_slice(actions);
        let Some((applied, staff_rooms_changed)) = self.apply_actions(state, &required, start)?
        else {
            return Ok(None);
        };
        let before_tick = drone_balance(state);
        self.tick(state, end)?;
        let recovered = drone_balance(state).saturating_sub(before_tick).max(0);
        next.recovered = next.recovered.saturating_add(recovered);

        let (end_ops, deliveries, used, orundum_drones) = if visit_at_end {
            let collect: Vec<_> = self
                .rooms
                .iter()
                .filter(|r| r.kind == "MANUFACTURE")
                .filter(|room| {
                    current_formula(state, &room.id).is_some_and(|id| {
                        self.formulas.get(&id).is_some_and(|f| {
                            f.item_id == GOLD_BAR
                                || room.production.enabled && free_formula(f)
                                || manage_orundum
                                    && self.options.orundum.as_ref().is_some_and(|o| {
                                        o.manufacture_slot == room.id && o.formula == id
                                    })
                        })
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
            if manage_orundum {
                deliveries.extend(self.deliver_orundum(state, end, None)?);
            }
            end_ops.extend(deliveries.iter().map(delivery_action));
            let available = drone_budget
                .saturating_sub(next.drones)
                .min(drone_balance(state))
                .min(self.options.max_drones_per_shift.unwrap_or(i64::MAX));
            let mut used = 0;
            if available > used && self.options.drone_priority != DronePriority::TradeFirst {
                let exp = self.boost_experience(state, end, available - used)?;
                *state = exp.state;
                used += exp.cost;
                end_ops.extend(exp.actions);
            }
            let orundum_drones = if available > used
                && manage_orundum
                && self.options.drone_priority != DronePriority::ExperienceOnly
            {
                self.boost_orundum_orders(
                    state,
                    end,
                    available - used,
                    orundum_before.saturating_sub(parent.orundum),
                    &mut end_ops,
                    &mut deliveries,
                )?
            } else {
                0
            };
            used += orundum_drones;
            if available > used && self.options.drone_priority != DronePriority::ExperienceOnly {
                let boost = self.boost_plan(state, end, available - used)?;
                *state = boost.state;
                used += boost.cost;
                end_ops.extend(boost.actions);
                deliveries.extend(boost.deliveries);
            }
            if available > used
                && self.options.drone_priority == DronePriority::TradeFirst
                && self.rooms.iter().any(|r| r.production.enabled)
            {
                let exp = self.boost_experience(state, end, available - used)?;
                *state = exp.state;
                used += exp.cost;
                end_ops.extend(exp.actions);
            }
            if self.drain_natural_drones && drone_budget > 0 && available > used {
                let tail = self.drain_drones(state, end, available - used)?;
                *state = tail.state;
                used += tail.cost;
                end_ops.extend(tail.actions);
                deliveries.extend(tail.deliveries);
            }
            (end_ops, deliveries, used, orundum_drones)
        } else {
            (Vec::new(), Vec::new(), 0, 0)
        };
        next.drones += used;
        let drones_left = drone_balance(state);
        let delta = state
            .get_i64(&["status", "gold"])
            .unwrap_or_default()
            .saturating_sub(before);
        next.lmd = next.lmd.saturating_add(delta);
        let exp_delta = self.experience(state).saturating_sub(exp_before);
        next.exp = next.exp.saturating_add(exp_delta);
        let orundum_delta = orundum::balance(state).saturating_sub(orundum_before);
        next.orundum = next.orundum.saturating_add(orundum_delta);
        let orundum_materials_spent: BTreeMap<_, _> = orundum_inputs
            .into_iter()
            .filter_map(|(id, before)| {
                let spent = before.saturating_sub(state.inventory_count(id));
                (spent > 0).then_some((id, spent))
            })
            .collect();
        for (&id, &spent) in &orundum_materials_spent {
            let total = next
                .orundum_materials_spent
                .entry(id.to_owned())
                .or_default();
            *total = total.saturating_add(spent);
            if self
                .options
                .orundum
                .as_ref()
                .and_then(|o| o.material_budget.get(id))
                .is_some_and(|limit| *total > *limit)
            {
                return Ok(None);
            }
        }
        next.bars = state.inventory_count(GOLD_BAR);
        if next.bars < self.reserve {
            return Ok(None);
        }
        next.orders += deliveries.len();
        next.changes += applied.len();
        next.steps.push(
            json!({"from": start, "through": end, "visitAtStart": visit_at_start, "visitAtEnd": visit_at_end, "netLmd": delta, "netExp": exp_delta, "netOrundum": orundum_delta, "goldBars": next.bars,
            "staffRoomsChanged": staff_rooms_changed, "orundumDrones": orundum_drones,
            "orundumMaterialsSpent": orundum_materials_spent, "actionsAtStart": applied, "operationsAtEnd": end_ops, "deliverAtEnd": deliveries, "dronesSpent": used,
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
    ensure!(
        options.shift_pattern.len() <= 24
            && options.shift_pattern.iter().all(|h| (1..=24).contains(h)),
        "shift_pattern must contain at most 24 intervals of 1..=24 hours"
    );
    ensure!(
        options.min_exp >= 0
            && (options.orundum.is_some() || options.min_lmd >= 0)
            && options.end_gold_reserve.is_none_or(|b| b >= 0),
        "min_exp and end_gold_reserve cannot be negative; a negative min_lmd requires orundum"
    );
    ensure!(
        (0..=1000).contains(&options.lmd_weight)
            && (0..=1000).contains(&options.exp_weight)
            && (options.lmd_weight > 0 || options.exp_weight > 0),
        "weights must be 0..=1000 and not both zero"
    );
    ensure!(
        options
            .max_drones_per_shift
            .is_none_or(|d| (0..=2000).contains(&d)),
        "max_drones_per_shift must be 0..=2000"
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
    let shifts = schedule::shifts(&options, start, finish)?;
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
    let budget = if options.drain_natural_drones {
        i64::MAX
    } else {
        options.max_drones
    };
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
    }
    let plan_drones = drone_balance(&mut state);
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
                    &mut state,
                    &f.require_rooms,
                    &f.require_stages,
                )
        })
        .map(|f| (f.formula_id.as_str(), f))
        .collect();
    let gold_formula = unlocked
        .values()
        .find(|f| f.item_id == GOLD_BAR)
        .map(|f| f.formula_id.clone())
        .ok_or_else(|| anyhow::anyhow!("no unlocked free gold bar formula"))?;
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
            let mut production = RoomProduction::default();
            if kind == "MANUFACTURE"
                && options
                    .orundum
                    .as_ref()
                    .is_none_or(|o| o.manufacture_slot != id)
            {
                let policy = options.room_production.get(&id).or(default_production);
                let get_exp = || {
                    exp_formula
                        .clone()
                        .ok_or_else(|| anyhow::anyhow!("no unlocked experience formula for {id}"))
                };
                production.enabled = policy.is_some();
                match policy {
                    None => {
                        production.options.push(gold_formula.clone());
                        if let Some(original) = current_formula(&mut state, &id).filter(|f| {
                            f != &gold_formula && formulas.get(f).is_some_and(free_formula)
                        }) {
                            production.options.push(original);
                        }
                    }
                    Some(Production::Mode(ProductionMode::Keep)) => (),
                    Some(Production::Mode(ProductionMode::Gold)) => {
                        production.mandatory = Some(gold_formula.clone())
                    }
                    Some(Production::Mode(ProductionMode::Experience)) => {
                        production.mandatory = Some(get_exp()?)
                    }
                    Some(Production::Mode(ProductionMode::Auto)) => {
                        production.options.push(gold_formula.clone());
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
                }
            }
            let auto_assignment = options.change_staff && !options.locked_rooms.contains(&id);
            if !auto_assignment {
                locked.extend(ids(&slot).into_iter().filter(|&id| id > 0));
            }
            rooms.push(Room {
                id,
                kind: kind.to_owned(),
                seats: capacity as usize,
                production,
                auto_assignment,
            });
        } else {
            locked.extend(ids(&slot).into_iter().filter(|&id| id > 0));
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
    if let Some(plan) = &options.orundum {
        orundum::validate(plan, &options, &rooms, &formulas, &mut state, &trading)?;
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
        options: &options,
        exp_items,
    };
    let mut baseline = Node {
        state,
        lmd: 0,
        exp: 0,
        orundum: 0,
        orundum_materials_spent: BTreeMap::new(),
        bars: starting_bars,
        orders: 0,
        changes: 0,
        drones: 0,
        recovered: 0,
        steps: Vec::new(),
    };
    let mut frontier = vec![baseline.fork()];
    let mut evaluated = 0;
    for (i, period) in shifts.into_iter().enumerate() {
        let shift = i + 1;
        let end = period.end;
        baseline = model
            .evaluate(&baseline, &[], period, 0, false, None)?
            .ok_or_else(|| {
                anyhow::anyhow!("existing assignment violates the opening gold reserve")
            })?;
        let mut candidates = Vec::new();
        let modes: &[Option<bool>] = if options.orundum.is_some() {
            &[Some(false), Some(true)]
        } else {
            &[None]
        };
        for mut parent in frontier {
            if !period.can_plan() {
                evaluated += 1;
                if let Some(child) = model.evaluate(&parent, &[], period, budget, true, None)? {
                    candidates.push(child);
                }
            } else if options.refine_rounds == 0 {
                let actions = model.actions(&mut parent.state, options.branches);
                for &mode in modes {
                    for plan in &actions {
                        evaluated += 1;
                        if let Some(child) =
                            model.evaluate(&parent, plan, period, budget, true, mode)?
                        {
                            candidates.push(child);
                        }
                    }
                }
            } else {
                for &mode in modes {
                    candidates.extend(model.search_shift(
                        parent.fork(),
                        period,
                        &options,
                        &mut evaluated,
                        mode,
                    )?);
                }
            }
        }
        // 与强制配方冲突的原始排班只作对照，不能返回为规划结果。
        if (!options.drain_natural_drones || candidates.is_empty())
            && options.orundum.is_none()
            && !model.rooms.iter().any(|r| r.production.mandatory.is_some())
        {
            candidates.push(baseline.fork());
        }
        ensure!(
            !candidates.is_empty(),
            "no feasible plan found at shift {shift}: no candidate satisfies the operating constraints (including any material budget); check the configuration or increase search width"
        );
        if end == finish {
            let goal = options.orundum.as_ref().map_or(0, |o| o.min);
            let gold = options.end_gold_reserve.unwrap_or(0);
            let gaps = |n: &Node| {
                [
                    ("orundum", goal, n.orundum),
                    ("net LMD", options.min_lmd, n.lmd),
                    ("EXP", options.min_exp, n.exp),
                    ("ending gold bars", gold, n.bars),
                ]
            };
            let meets_targets = |n: &Node| gaps(n).iter().all(|(_, target, got)| got >= target);
            if !candidates.iter().any(meets_targets) {
                // 只展示同一候选的缺口，不将不同候选的各项最高值拼成一个方案。
                let closest = candidates
                    .iter()
                    .min_by_key(|n| {
                        let values = gaps(n);
                        let missing = values
                            .iter()
                            .filter(|(_, target, got)| got < target)
                            .count();
                        let [jade, lmd, exp, bars] =
                            values.map(|(_, target, got)| target.saturating_sub(got).max(0));
                        (
                            missing,
                            jade,
                            lmd,
                            exp,
                            bars,
                            std::cmp::Reverse(model.rank(n, true)),
                        )
                    })
                    .expect("non-empty candidate list");
                let deficits = gaps(closest)
                    .into_iter()
                    .filter(|(_, target, got)| got < target)
                    .map(|(name, target, got)| {
                        format!(
                            "{name} {got}/{target} (short by {})",
                            target.saturating_sub(got)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                bail!(
                    "no feasible plan found at shift {shift}; closest sampled candidate: {deficits}. This does not prove infeasibility"
                );
            }
            candidates.retain(meets_targets);
        }
        candidates.sort_by_key(|n| std::cmp::Reverse(model.rank(n, end == finish)));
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
        if let Some(o) = &options.orundum {
            if end < finish {
                orundum::retain_frontier(&mut candidates, options.beam, o.min, &model);
            } else {
                candidates.truncate(options.beam);
            }
        } else {
            candidates.truncate(options.beam);
        }
        frontier = candidates;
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
        "improvementLmd": best.lmd.saturating_sub(baseline.lmd),
        "improvementExp": best.exp.saturating_sub(baseline.exp),
        "improvementOrundum": best.orundum.saturating_sub(baseline.orundum),
        "experienceFormulaId": exp_formula, "configuration": &options
    }))
}
