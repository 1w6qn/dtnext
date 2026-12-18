//! 固定布局的基建收益规划，只在存档副本上调用现行规则。

use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use anyhow::{Result, bail, ensure};
use dtnext_data::Package;
use dtnext_rules_base as rules;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use dtnext_rules_base::building_timeline::{self as building, BuildingTickResources, CURRENT_VERSION};

mod boost;
mod candidates;
mod daily;
pub use daily::DailyOptions;
mod history;
use history::History;
mod model;
mod operations;
mod orundum;
pub(crate) mod proof;
mod reference;
mod replay;
pub use orundum::OrundumPlan;
mod report;
pub(crate) use report::SolvedPlan;
use report::{ShiftActions, ShiftDetail, Step};
mod schedule;
mod search;
mod timeline;
pub(crate) mod resume;
use schedule::Shift;
use schedule::VisitSchedule;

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
    #[serde(skip_serializing_if = "DailyOptions::is_empty")]
    pub daily: DailyOptions,
    pub max_staff_rooms_per_shift: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_total_staff_room_changes: Option<usize>,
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
            daily: DailyOptions::default(),
            max_staff_rooms_per_shift: None,
            max_total_staff_room_changes: None,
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
    Formulas(RecipeChoices),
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

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeChoices {
    pub formulas: Vec<String>,
}

#[derive(Default)]
struct RoomProduction {
    options: Vec<String>,
    mandatory: Option<String>,
    enabled: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Assign(String, Vec<i64>),
    Formula(String, String, Option<i64>),
    TradeGold(String),
    TradeOrundum(String),
}

/// One exact action prefix in a single immutable parent frame. Equality
/// includes action order and identities; no branch state is approximated.
struct OpeningPrefix {
    start: i64,
    actions: Vec<Action>,
    state: PlayerState,
    staff_rooms: BTreeSet<String>,
    applied: Vec<Value>,
}

impl OpeningPrefix {
    fn apply(
        state: &mut PlayerState, actions: &[Action], start: i64, cached: &mut Option<Self>,
        mut extend: impl FnMut(&mut PlayerState, &[Action], i64, &mut BTreeSet<String>, &mut Vec<Value>) -> Result<bool>,
    ) -> Result<Option<(Vec<Value>, usize)>> {
        let (prefix, last) = actions.split_at(actions.len().saturating_sub(1));
        if prefix.is_empty() {
            let mut staff_rooms = BTreeSet::new();
            let mut applied = Vec::new();
            return Ok(extend(state, actions, start, &mut staff_rooms, &mut applied)?
                .then_some((applied, staff_rooms.len())));
        }
        if cached.as_ref().is_none_or(|known| known.start != start || known.actions != prefix) {
            let mut staff_rooms = BTreeSet::new();
            let mut applied = Vec::new();
            if !extend(state, prefix, start, &mut staff_rooms, &mut applied)? { return Ok(None); }
            *cached = Some(Self { start, actions: prefix.to_vec(), state: state.fork(), staff_rooms, applied });
        } else if let Some(known) = cached {
            *state = known.state.fork();
        }
        let known = cached.as_ref().expect("a successful opening has a prefix");
        let mut staff_rooms = known.staff_rooms.clone();
        let mut applied = known.applied.clone();
        Ok(extend(state, last, start, &mut staff_rooms, &mut applied)?
            .then_some((applied, staff_rooms.len())))
    }
}

#[cfg(test)]
mod opening_prefix_tests {
    use super::*;

    #[test]
    fn exact_prefix_forks_success_rejection_and_next_success() -> Result<()> {
        fn act(state: &mut PlayerState, actions: &[Action], start: i64,
            touched: &mut BTreeSet<String>, applied: &mut Vec<Value>) -> Result<bool> {
            for action in actions {
                let Action::Assign(slot, ids) = action else { unreachable!() };
                // Model a same-time move that touches both its source and
                // destination and can fail after writing to the branch.
                state.set_i64(&["building", "source"], start)?;
                state.set_i64(&["building", slot], ids[0])?;
                touched.extend(["source".to_owned(), slot.clone()]);
                if ids[0] == -1 { return Ok(false); }
                applied.push(action.json(0));
            }
            Ok(true)
        }
        let base = PlayerState::from_save_str(r#"{"building":{"source":99}}"#)?;
        let mut cached = None;
        let mut prefix_calls = 0;
        for (start, value) in [(10, 2), (10, -1), (10, 3), (11, 4)] {
            let mut real = base.fork();
            let mut direct = base.fork();
            let actions = [Action::Assign("middle".to_owned(), vec![1]), Action::Assign("last".to_owned(), vec![value])];
            let mut touched = BTreeSet::new();
            let mut applied = Vec::new();
            let uncached = act(&mut direct, &actions, start, &mut touched, &mut applied)?
                .then_some((applied, touched.len()));
            let got = OpeningPrefix::apply(&mut real, &actions, start, &mut cached, |state, rows, at, touched, applied| {
                if rows == &actions[..1] { prefix_calls += 1; }
                act(state, rows, at, touched, applied)
            })?;
            assert_eq!(got, uncached);
            assert_eq!(real.user_json(), direct.user_json());
        }
        assert_eq!(prefix_calls, 2, "one actual application per timestamp");
        Ok(())
    }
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
    gold_formula: Option<String>,
    exp_formula: Option<String>,
    reserve: i64,
    delivery_floor: i64,
    input_capacity: i64,
    boost_beam: usize,
    drain_natural_drones: bool,
    options: &'a Options,
    with_details: bool,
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
    staff_room_changes: usize,
    drones: i64,
    recovered: i64,
    steps: History,
    witness: proof::Trace,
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
            staff_room_changes: self.staff_room_changes,
            drones: self.drones,
            recovered: self.recovered,
            steps: self.steps.clone(),
            witness: self.witness.clone(),
        }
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
    fn experience_quantum(&self) -> i64 {
        self.exp_items.values().fold(0_i64, |mut gcd, &value| {
            let mut remaining = value;
            while remaining != 0 { (gcd, remaining) = (remaining, gcd % remaining); }
            gcd
        })
    }

    fn exact_experience(&self, state: &mut PlayerState) -> Result<i64> {
        self.exp_items.iter().try_fold(0_i64, |sum, (id, value)| {
            sum.checked_add(state.inventory_count(id).checked_mul(*value)?)
        }).ok_or_else(|| anyhow::anyhow!("经验库存超出精确验证的数值范围"))
    }

    fn experience(&self, state: &mut PlayerState) -> i64 {
        self.exp_items
            .iter()
            .map(|(id, exp)| state.inventory_count(id).saturating_mul(*exp))
            .fold(0_i64, i64::saturating_add)
    }

    fn score(&self, lmd: i64, exp: i64) -> (i128, i64, i64) {
        match self.options.objective {
            Objective::Lmd => (i128::from(lmd), if self.options.min_exp == 0 { 0 } else { exp }, 0),
            Objective::Experience => (i128::from(exp), lmd, 0),
            Objective::Balanced => (
                i128::from(lmd) * i128::from(self.options.lmd_weight)
                    + i128::from(exp) * i128::from(self.options.exp_weight),
                lmd,
                exp,
            ),
        }
    }

    fn drone_rank(&self, drones: i64) -> i64 {
        if self.drain_natural_drones { drones } else { -drones }
    }

    fn terminal_rank(&self, lmd: i64, exp: i64, drones: i64, changes: usize, bars: i64) -> candidates::Rank {
        let (main, secondary, tertiary) = self.score(lmd, exp);
        (main, secondary, tertiary, self.drone_rank(drones), -(changes as i128), bars, 0)
    }

    fn rank(&self, node: &Node, terminal: bool) -> candidates::Rank {
        let effort = i128::from(self.options.daily.cost_per_room) * node.staff_room_changes as i128;
        if terminal {
            let mut rank = self.terminal_rank(node.lmd, node.exp, node.drones, node.changes, node.bars);
            rank.0 -= effort;
            return rank;
        }
        let (main, secondary, tertiary) = self.score(node.lmd, node.exp);
        let main = main - effort;
        // 相同目标收益时，仍优先缩小最低收益缺口。
        let remaining = -i128::from(self.options.min_exp.saturating_sub(node.exp).max(0))
            - i128::from(self.options.min_lmd.saturating_sub(node.lmd).max(0));
        (
            main,
            secondary,
            tertiary,
            node.bars,
            remaining,
            self.drone_rank(node.drones),
            -(node.changes as i128),
        )
    }

    fn tick(&self, state: &mut PlayerState, ts: i64) -> Result<()> {
        building::tick_elapsed(
            state,
            self.tick,
            ts,
            CURRENT_VERSION,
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
            .filter(|r| r.kind == "TRADING" && !self.options.daily.fixed_trades.contains(&r.id))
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
        let mut preferred = Vec::new();
        let mut mixed = Vec::new();
        let mut refreshed_all = Vec::new();
        let mut taken = BTreeSet::new();
        for (index, r) in self.rooms.iter().enumerate() {
            if r.kind == "MANUFACTURE" && r.production.mandatory.is_none() {
                let current = current_formula(state, &r.id);
                let active =
                    state.get_i64(&["building", "rooms", "MANUFACTURE", &r.id, "state"]) == Some(1);
                if r.production.enabled && r.production.options.len() >= 2 {
                    let choices: Vec<_> = r.production.options.iter().map(|recipe|
                        (!active || current.as_ref() != Some(recipe))
                            .then(|| Action::Formula(r.id.clone(), recipe.clone(), None))
                    ).collect();
                    mixed.push(choices);
                }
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
                        preferred.push(action);
                    }
                }
            }
            if !r.auto_assignment || self.options.max_staff_rooms_per_shift == Some(0)
                || self.options.max_total_staff_room_changes == Some(0) {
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
                    if self.options.daily.locked_staff.contains(place) {
                        continue;
                    }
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
            let mut positions: Vec<_> = (0..team.len())
                .filter(|&pos| !self.options.daily.locked_staff.contains(&team[pos]))
                .collect();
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
            if r.kind == "TRADING" && team.len() >= 2 && team[0] > 0 && team[1] > 0
                && !team[..2].iter().any(|id| self.options.daily.locked_staff.contains(id)) {
                team.swap(0, 1);
                row[index].push(vec![Action::Assign(r.id.clone(), team)]);
            }
        }
        if !preferred.is_empty() {
            proposals.push(preferred.clone());
        }
        let alternate: Vec<_> = mixed.iter().filter_map(|pair| pair[1].clone()).collect();
        if !alternate.is_empty() {
            proposals.push(alternate.clone());
        }
        if !strategies.is_empty() && !preferred.is_empty() {
            proposals.push(strategies.iter().chain(&preferred).cloned().collect());
        }
        if !refreshed_all.is_empty() {
            proposals.push(refreshed_all.clone());
            if !alternate.is_empty() {
                proposals.push(
                    alternate.into_iter().chain(refreshed_all.iter().cloned()).collect(),
                );
            }
            if !preferred.is_empty() || !strategies.is_empty() {
                proposals.push(
                    strategies
                        .into_iter()
                        .chain(preferred)
                        .chain(refreshed_all)
                        .collect(),
                );
            }
        }
        let mut seen = BTreeSet::new();
        proposals.retain(|plan| seen.insert(plan.clone()));
        // 小布局直接覆盖全部二选一配方；分支不足时轮转分界，仍为换班留出空间。
        let available = limit.saturating_sub(proposals.len());
        let mixed_budget = if self.rooms.iter().any(|r| r.auto_assignment)
            && self.options.max_staff_rooms_per_shift != Some(0)
        {
            available.div_ceil(2)
        } else {
            available
        };
        for plan in mixed_production(&mixed, mixed_budget) {
            if seen.insert(plan.clone()) {
                proposals.push(plan);
            }
        }
        // 配方已有整组候选。优先给生产房各一次换人机会，避免宿舍和重复配方耗尽预算。
        for (room, choices) in self.rooms.iter().zip(&row) {
            if proposals.len() >= limit {
                break;
            }
            if matches!(room.kind.as_str(), "MANUFACTURE" | "TRADING") {
                if let Some(team) = choices.iter().find(|plan| {
                    matches!(plan.first(), Some(Action::Assign(..))) && !seen.contains(*plan)
                }) {
                    seen.insert(team.clone());
                    proposals.push(team.clone());
                }
            }
        }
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
        // 小候选池常有余量。将同房的单人替换合并成整队，并一并尝试开工配方。
        for (index, choices) in row.iter().enumerate() {
            if proposals.len() >= limit {
                break;
            }
            add_team_variants(&self.rooms[index], &seats[index], choices, |plan| {
                if seen.insert(plan.clone()) {
                    proposals.push(plan);
                }
                proposals.len() < limit
            });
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

    fn deliver_order(
        &self,
        state: &mut PlayerState,
        now: i64,
        slot: &String,
        id: i64,
    ) -> Result<Option<rules::trading::DeliveredOrder>> {
        let mut outcome = rules::delivery_order(state, self.tick.package, now, slot, Some(id))?;
        let receipt = outcome.rooms.get_mut(slot).and_then(Vec::pop);
        if receipt.is_some() {
            rules::recompute_char_scales_at(state, self.tick.package, now)?;
            rules::refresh_trading_timeline(
                state,
                self.tick.trading,
                std::slice::from_ref(slot),
                now,
            )?;
        }
        Ok(receipt)
    }

    fn deliver(&self, state: &mut PlayerState, end: i64) -> Result<Vec<Value>> {
        let available = state.inventory_count(GOLD_BAR).saturating_sub(self.delivery_floor);
        let orders = self.gold_orders(state);
        let mut deliveries = Vec::new();
        for choice in best_deliveries(&orders, available) {
            let order = &orders[choice];
            let Some(receipt) = self.deliver_order(state, end, &order.slot, order.id)? else {
                continue;
            };
            let bars: i64 = receipt
                .delivery
                .iter()
                .filter(|cost| cost.id == GOLD_BAR)
                .map(|cost| cost.count)
                .sum();
            let lmd = receipt
                .gain
                .filter(|gain| gain.id == LMD && gain.ty == "GOLD")
                .map_or(0, |gain| gain.count);
            deliveries.push(json!({
                "slotId": order.slot, "orderId": receipt.inst_id, "goldBars": bars, "lmd": lmd
            }));
        }
        Ok(deliveries)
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
        Ok(self.extend_actions(state, actions, start, &mut staff_rooms, &mut applied)?
            .then_some((applied, staff_rooms.len())))
    }

    fn extend_actions(
        &self,
        state: &mut PlayerState,
        actions: &[Action],
        start: i64,
        staff_rooms: &mut BTreeSet<String>,
        applied: &mut Vec<Value>,
    ) -> Result<bool> {
        for action in actions {
            let before = matches!(action, Action::Assign(..)).then(|| Self::staff_rosters(state));
            let changed = match action {
                Action::Assign(slot, ids) => {
                    let outcome = rules::assign_char(state, Some(self.package), start, slot, ids)?;
                    if outcome.reject.is_some() {
                        return Ok(false);
                    }
                    outcome.changed
                }
                Action::Formula(slot, id, count) => {
                    let outcome = rules::change_manufacture_solution(
                        state,
                        self.tick.package,
                        self.tick.formulas,
                        slot,
                        id,
                        count.unwrap_or(self.input_capacity),
                        self.input_capacity,
                        start,
                    )?;
                    if !outcome.accepted {
                        return Ok(false);
                    }
                    self.refresh_factory(state, std::slice::from_ref(slot), start)?;
                    true
                }
                Action::TradeGold(slot) | Action::TradeOrundum(slot) => {
                    let strategy = if matches!(action, Action::TradeGold(_)) {
                        "O_GOLD"
                    } else {
                        "O_DIAMOND"
                    };
                    let outcome = rules::trading::change_strategy_with_constants(
                        state, self.tick.trading, slot, strategy,
                    )?;
                    if !outcome.room_found
                        || state.get_str(&["building", "rooms", "TRADING", slot, "strategy"])
                            .as_deref() != Some(strategy)
                    {
                        return Ok(false);
                    }
                    outcome.changed
                }
            };
            if changed {
                if !self.options.daily.funds_available(state) {
                    return Ok(false);
                }
                applied.push(action.json(self.input_capacity));
                if let Some(before) = before {
                    let after = Self::staff_rosters(state);
                    if !self.options.daily.preserves_staff(&before, &after) {
                        return Ok(false);
                    }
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
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    fn staff_limit(&self, parent: &Node) -> usize {
        let per_shift = self.options.max_staff_rooms_per_shift.unwrap_or(usize::MAX);
        self.options.max_total_staff_room_changes.map_or(per_shift, |cap| {
            per_shift.min(cap.saturating_sub(parent.staff_room_changes))
        })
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
        self.evaluate_with_opening(parent, actions, shift, drone_budget, enforce_production, orundum_active, None, None)
    }

    /// The proof may inspect the settled same-time opening after all known
    /// actions, before the costly full interval. Normal simulation never
    /// supplies this strictly conservative predicate.
    fn evaluate_with_opening(
        &self,
        parent: &Node,
        actions: &[Action],
        shift: Shift,
        drone_budget: i64,
        enforce_production: bool,
        orundum_active: Option<bool>,
        opening: Option<&mut dyn FnMut(&mut PlayerState) -> bool>,
        opening_prefix: Option<&mut Option<OpeningPrefix>>,
    ) -> Result<Option<Node>> {
        let Shift {
            start,
            end,
            visit_at_end,
            ..
        } = shift;
        debug_assert!(shift.can_plan() || (actions.is_empty() && orundum_active.is_none()));
        let manage_orundum = enforce_production && self.options.orundum.is_some();
        let mut next = parent.fork();
        let state = &mut next.state;
        let before = state.get_i64(&["status", "gold"]).unwrap_or_default();
        let exp_before = self.exact_experience(state)?;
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
                parent.orundum,
                &mut required,
            );
        }
        required.extend_from_slice(actions);
        let actions = match opening_prefix {
            Some(prefix) => OpeningPrefix::apply(state, &required, start, prefix,
                |s, steps, at, rooms, applied| self.extend_actions(s, steps, at, rooms, applied))?,
            None => self.apply_actions(state, &required, start)?,
        };
        let Some((applied, staff_rooms_changed)) = actions
        else {
            return Ok(None);
        };
        if staff_rooms_changed > self.staff_limit(parent) { return Ok(None); }
        if opening.is_some_and(|check| !check(state)) { return Ok(None); }
        next.staff_room_changes += staff_rooms_changed;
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
                self.collect(state, &collect, 1, end)?;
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
            // 满仓时溢出的无人机不能消费，也不能借用后续班次才会恢复的量。
            let allowance = if self.drain_natural_drones {
                drone_budget.min(next.recovered)
            } else {
                drone_budget
            };
            let available = allowance
                .saturating_sub(next.drones)
                .min(drone_balance(state).saturating_sub(self.options.daily.reserve_drones).max(0))
                .min(self.options.max_drones_per_shift.unwrap_or(i64::MAX));
            let mut used = 0;
            if available > 0
                && self.options.drone_priority != DronePriority::ExperienceOnly
                && self.delivery_floor > state.inventory_count(GOLD_BAR)
            {
                let gold = self.boost_products(state, end, available, boost::Product::Reserve)?;
                *state = gold.state;
                used += gold.cost;
                end_ops.extend(gold.actions);
            }
            if available > used && self.options.drone_priority != DronePriority::TradeFirst {
                let exp =
                    self.boost_products(state, end, available - used, boost::Product::Experience)?;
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
                let exp =
                    self.boost_products(state, end, available - used, boost::Product::Experience)?;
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
        let delta = state
            .get_i64(&["status", "gold"])
            .unwrap_or_default()
            .saturating_sub(before);
        next.lmd = next.lmd.saturating_add(delta);
        let exp_delta = self.exact_experience(state)?.checked_sub(exp_before)
            .ok_or_else(|| anyhow::anyhow!("班次经验差额超出精确验证的数值范围"))?;
        next.exp = next.exp.checked_add(exp_delta)
            .ok_or_else(|| anyhow::anyhow!("累计经验差额超出精确验证的数值范围"))?;
        let orundum_delta = orundum::balance(state).saturating_sub(orundum_before);
        next.orundum = next.orundum.saturating_add(orundum_delta);
        let orundum_materials_spent: BTreeMap<_, _> = orundum_inputs
            .into_iter()
            .filter_map(|(id, before)| {
                let spent = before.saturating_sub(state.inventory_count(id));
                (spent > 0).then(|| (id.to_owned(), spent))
            })
            .collect();
        for (id, &spent) in &orundum_materials_spent {
            let total = next
                .orundum_materials_spent
                .entry(id.clone())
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
        if manage_orundum && !self.options.daily.funds_available(state) {
            return Ok(None);
        }
        if next.bars < self.reserve {
            return Ok(None);
        }
        next.orders += deliveries.len();
        next.changes += applied.len();
        let details = self.with_details.then(|| ShiftDetail {
            net_lmd: delta,
            net_exp: exp_delta,
            net_orundum: orundum_delta,
            gold_bars: next.bars,
            orundum_drones,
            orundum_materials_spent,
            deliver_at_end: deliveries,
            drones_spent: used,
            natural_drones_recovered: recovered,
            drones_left: drone_balance(state),
        });
        next.steps.push(Step {
            shift,
            staff_rooms_changed,
            actions: Rc::new(ShiftActions {
                actions_at_start: applied,
                operations_at_end: end_ops,
            }),
            details,
        });
        Ok(Some(next))
    }
}

fn add_team_variants(
    room: &Room,
    seats: &[i64],
    choices: &[Vec<Action>],
    mut offer: impl FnMut(Vec<Action>) -> bool,
) {
    // 只组合单房操作，跨房交换必须保留原来的成对动作。
    let mut teams = Vec::new();
    let mut replacements = BTreeSet::new();
    let mut recipes = vec![None];
    for plan in choices {
        match plan.as_slice() {
            [Action::Assign(_, team)] => {
                teams.push(team);
                for (pos, &id) in team.iter().enumerate() {
                    if id > 0 && seats.get(pos) != Some(&id) {
                        replacements.insert((pos, id));
                    }
                }
            }
            [recipe @ Action::Formula(..)] => recipes.push(Some(recipe)),
            _ => {}
        }
    }
    for base in teams {
        for &(pos, id) in &replacements {
            if base.contains(&id) {
                continue;
            }
            let mut team = base.clone();
            team[pos] = id;
            let assign = Action::Assign(room.id.clone(), team);
            for &recipe in &recipes {
                let mut plan = Vec::new();
                plan.extend(recipe.cloned());
                plan.push(assign.clone());
                if !offer(plan) {
                    return;
                }
            }
        }
    }
}

fn mixed_production(choices: &[Vec<Option<Action>>], budget: usize) -> Vec<Vec<Action>> {
    let n = choices.len();
    if n < 2 || budget == 0 {
        return Vec::new();
    }
    let plan = |select: &dyn Fn(usize) -> usize| {
        choices.iter().enumerate().filter_map(|(i, row)| row[select(i)].clone()).collect()
    };
    if choices.iter().all(|row| row.len() == 2) {
        if let Some(count) = 1usize.checked_shl(n as u32).filter(|count| *count - 2 <= budget) {
            return (1..count - 1).map(|mask| plan(&|i| (mask >> i) & 1)).collect();
        }
        return (0..budget.min(n.saturating_mul(n - 1)))
            .map(|k| {
                let offset = k / (n - 1);
                let split = 1 + k % (n - 1);
                plan(&|i| usize::from((i + offset) % n < split))
            }).collect();
    }
    // For explicit multi-recipe lists, enumerate the small Cartesian product
    // exactly. If it does not fit, stagger every station through its own list.
    // This affects only fast search, never the exact proof decision space.
    let width = choices.iter().try_fold(1_usize, |total, row| total.checked_mul(row.len()));
    if let Some(width) = width.filter(|&w| w <= budget) {
        let mut stride = 1;
        let strides: Vec<_> = choices.iter().map(|row| {
            let previous = stride;
            stride *= row.len();
            previous
        }).collect();
        (0..width).map(|k| plan(&|i| (k / strides[i]) % choices[i].len())).collect()
    } else {
        (0..budget).map(|k|
            plan(&|i| ((i + k % n) % n + k / n) % choices[i].len())
        ).collect()
    }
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

impl Options {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            (1..=168).contains(&self.hours) && (1..=24).contains(&self.shift_hours),
            "hours must be 1..=168 and shift-hours 1..=24"
        );
        ensure!(
            (1..=12).contains(&self.beam) && (2..=96).contains(&self.branches),
            "beam must be 1..=12 and branches 2..=96"
        );
        ensure!(self.refine_rounds <= 6, "refine-rounds must be 0..=6");
        ensure!(self.max_total_staff_room_changes.is_none_or(|n| n <= 4096),
            "max_total_staff_room_changes must be 0..=4096");
        ensure!(!self.drain_natural_drones || self.max_drones == 0, "natural drones and a fixed drone budget cannot be combined");
        ensure!(
            (1..=8).contains(&self.boost_beam),
            "boost-beam must be 1..=8"
        );
        ensure!(
            self.shift_pattern.len() <= 24
                && self.shift_pattern.iter().all(|h| (1..=24).contains(h)),
            "shift_pattern must contain at most 24 intervals of 1..=24 hours"
        );
        schedule::validate(self)?;
        for production in self.default_production.iter().chain(self.room_production.values()) {
            if let Production::Formulas(list) = production {
                let distinct: BTreeSet<_> = list.formulas.iter().collect();
                ensure!((1..=8).contains(&list.formulas.len()) && distinct.len() == list.formulas.len()
                    && list.formulas.iter().all(|r| !r.is_empty()),
                    "formula choices must contain 1..=8 distinct formula IDs");
            }
        }
        ensure!(
            self.min_exp >= 0
                && (self.orundum.is_some() || self.min_lmd >= 0)
                && self.end_gold_reserve.is_none_or(|b| b >= 0),
            "min_exp and end_gold_reserve cannot be negative; a negative min_lmd requires orundum"
        );
        ensure!(
            (0..=1000).contains(&self.lmd_weight)
                && (0..=1000).contains(&self.exp_weight)
                && (self.lmd_weight > 0 || self.exp_weight > 0),
            "weights must be 0..=1000 and not both zero"
        );
        ensure!(
            self
                .max_drones_per_shift
                .is_none_or(|d| (0..=2000).contains(&d)),
            "max_drones_per_shift must be 0..=2000"
        );
        Ok(())
    }
}

pub(crate) enum Check {
    None,
    Proof(proof::Request),
    Exhaustive,
    Tree,
    Seat(String),
}

/// 在存档的副本上沿线上业务时钟评估排班。
pub(crate) fn solve(
    snapshot: &PlayerState,
    package: &Package,
    mut options: Options,
    with_details: bool,
    check: Check,
) -> Result<SolvedPlan> {
    options.validate()?;
    ensure!(options.daily.is_empty() || matches!(&check, Check::None),
        "日常锁定、无人机保留量和操作权重不参与最优性核验");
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
    let horizon = start
        .checked_add(options.hours * 3600)
        .ok_or_else(|| anyhow::anyhow!("time overflow"))?;
    let finish = options.daily.until.unwrap_or(horizon);
    ensure!(start < finish && finish <= horizon, "剩余时段已结束或超过计划范围");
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
        CURRENT_VERSION,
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
            state
                .get_i64(&["building", "status", "labor", "value"])
                .is_some_and(|value| value >= 0)
                && state
                    .get_i64(&["building", "status", "labor", "maxValue"])
                    .is_none_or(|cap| cap >= opening_drones),
            "snapshot needs a valid drone inventory"
        );
    }
    if !options.daily.material_floor.is_empty() {
        let plan = options.orundum.as_mut().ok_or_else(|| anyhow::anyhow!("库存保留线需要选定搓玉配方"))?;
        for (id, &floor) in &options.daily.material_floor {
            let stock = state.inventory_count(id);
            ensure!((0..=stock).contains(&floor), "材料 {id} 现存 {stock}，无法保留 {floor}，请刷新后调整");
            let available = stock - floor;
            let cap = plan.material_budget.entry(id.clone()).or_insert(available);
            *cap = (*cap).min(available);
        }
    }
    let starting_bars = state.inventory_count(GOLD_BAR).max(0);
    let mut model =
        Model::from_building(package, &options, tick, &mut state, starting_bars, with_details)?;
    let opening = state.fork();
    let baseline = Node {
        state,
        lmd: 0,
        exp: 0,
        orundum: 0,
        orundum_materials_spent: BTreeMap::new(),
        bars: starting_bars,
        orders: 0,
        changes: 0,
        staff_room_changes: 0,
        drones: 0,
        recovered: 0,
        steps: History::default(),
        witness: proof::Trace::default(),
    };
    let mut reference = match check {
        Check::None | Check::Seat(_) | Check::Proof(_) => None,
        Check::Exhaustive => Some(reference::enumerate(&model, baseline.fork(), &shifts)?),
        Check::Tree => Some(reference::tree(&model, baseline.fork(), &shifts)?),
    };
    let seat_check = if let Check::Seat(seat) = &check {
        Some((seat.clone(), baseline.fork()))
    } else {
        None
    };
    let mut proof = None;
    let search::SearchResult { baseline, best, evaluated } = if let Check::Proof(request) = check {
        let (result, report) = proof::run(&mut model, baseline, &shifts, budget, request)?;
        proof = Some(report);
        result
    } else {
        search::run(&mut model, baseline, &shifts, finish, budget).map_err(|e| {
            if let Some(r) = &reference {
                e.context(format!(
                    "exhaustive reference found a feasible plan with objective {}",
                    r.objective
                ))
            } else {
                e
            }
        })?
    };
    let replay = model.verify(&opening, &best, true)
        .map_err(|e| anyhow::anyhow!("planned actions failed offline replay: {e:#}"))?;
    if let Some((seat, initial)) = seat_check {
        reference = Some(reference::seat(&model, initial, &best, &seat)?);
    }
    if with_details {
        model.verify(&opening, &baseline, false)
            .map_err(|e| anyhow::anyhow!("baseline failed offline replay: {e:#}"))?;
    }
    let objective = model.rank(&best, true).0;
    let roster = (with_details && options.daily.timeline).then(|| model.staff_classes(&opening));
    let mut details = with_details.then(|| json!({
        "objectiveValue": objective,
        "grossObjective": model.score(best.lmd, best.exp).0,
        "roomChangePenalty": i128::from(options.daily.cost_per_room) * best.staff_room_changes as i128,
        "method": if proof.is_some() { "joint_schedule_enumeration" } else { "bounded_beam_real_rules" },
        "provenOptimal": proof.as_ref().is_some_and(|p| p.complete),
        "replay": {"verified":true, "scope":"offline_building_rules", "best":replay},
        "startTs": start, "endTs": finish, "shiftHours": options.shift_hours,
        "savedBuildingTs": clock.or_else(|| snapshot.fork().get_i64(&["status", "lastRefreshTs"])),
        "droneCapacity": opening.fork().get_i64(&["building", "status", "labor", "maxValue"]),
        "openingRooms": model.rooms.iter().map(|room| json!({
            "slot": room.id, "kind": room.kind, "seats": room.seats,
            "occupants": room_ids(&mut opening.fork(), &room.id),
            "formula": current_formula(&mut opening.fork(), &room.id)
        })).collect::<Vec<_>>(),
        "contentHash": package.content_hash,
        "evaluatedCandidates": evaluated, "openingGoldBars": starting_bars, "openingGoldReserve": model.reserve,
        "maxDrones": (!options.drain_natural_drones).then_some(options.max_drones), "refineRounds": options.refine_rounds,
        "boostBeam": options.boost_beam,
        "drainNaturalDrones": options.drain_natural_drones,
        "snapshotOpeningDrones": opening_drones, "planOpeningDrones": opening_drones,
        "goldFormulaId": model.gold_formula,
        "baseline": baseline.period_json(finish - start), "best": best.period_json(finish - start),
        "assignedNames": best.assigned_names(snapshot, package, roster.iter().flat_map(|r| r.keys().copied())),
        "improvementLmd": best.lmd.saturating_sub(baseline.lmd),
        "improvementExp": best.exp.saturating_sub(baseline.exp),
        "improvementOrundum": best.orundum.saturating_sub(baseline.orundum),
        "experienceFormulaId": model.exp_formula, "configuration": &options
    }));
    if let Some(report) = details.as_mut() {
        if let Some(roles) = roster {
            report["staffClasses"] = json!(roles);
        }
        if options.daily.timeline || options.orundum.is_some() {
            report["orundumCatalog"] = model.orundum_catalog(&opening, &best);
        }
        if options.orundum.is_some() && options.daily.compare_regular {
            // 同一份状态、时钟、锁定和无人机额度。取消搓玉这一项，不把原排班当正常优化收益。
            let mut regular = options.clone();
            regular.orundum = None;
            regular.daily.compare_regular = false;
            regular.daily.timeline = false;
            regular.daily.material_floor.clear();
            regular.min_lmd = regular.min_lmd.max(0);
            report["regularPlan"] = match solve(snapshot, package, regular, false, Check::None) {
                Ok(other) => json!({
                    "verified":true, "summary":other.summary, "change":best.metrics().minus(&other.summary),
                    "startTs":other.start, "endTs":other.end
                }),
                Err(error) => json!({"verified":false, "reason":error.to_string()}),
            };
        }
    }
    if let (Some(proof), Some(report)) = (proof, details.as_mut()) {
        report["optimalityProof"] = proof.report;
    }
    if let (Some(reference), Some(report)) = (reference, details.as_mut()) {
        report["qualityCheck"] = reference.compare(&model, &best)?;
    }
    Ok(SolvedPlan {
        start,
        end: finish,
        configuration: options,
        summary: best.metrics(),
        evaluated,
        objective,
        details,
    })
}
