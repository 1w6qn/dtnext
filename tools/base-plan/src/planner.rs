mod boost;
mod candidates;
mod daily;
mod evaluation;
mod history;
mod model;
mod operations;
mod options;
mod orders;
mod orundum;
pub(crate) mod proof;
mod proposals;
mod reference;
mod replay;
mod report;
pub(crate) mod resume;
mod schedule;
mod scoring;
mod search;
mod timeline;

use evaluation::OpeningPrefix;
pub use options::{DronePriority, Objective, Options, Production, ProductionMode};
use orders::gold_order;

use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::Arc,
};

use anyhow::{Result, bail, ensure};
use dtnext_data::Package;
use dtnext_rules_base as rules;
use dtnext_state::{PlayerState, WalletCurrency};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use dtnext_rules_base::timeline::{self as building, BuildingTickResources, CURRENT_VERSION};

pub use daily::DailyOptions;
use history::History;
pub use orundum::OrundumPlan;
pub(crate) use report::SolvedPlan;
use report::{ShiftActions, ShiftDetail, Step};
use schedule::Shift;
use schedule::VisitSchedule;

#[derive(Default)]
struct Incumbent {
    best: Option<Node>,
    leaves: usize,
    feasible: usize,
}

impl Incumbent {
    fn consider(&mut self, model: &Model<'_>, child: Node) {
        self.leaves += 1;
        if model.meets_targets(&child) {
            self.feasible += 1;
            if self
                .best
                .as_ref()
                .is_none_or(|old| model.rank(&child, true) > model.rank(old, true))
            {
                self.best = Some(child);
            }
        }
    }
}

const GOLD_BAR: &str = "3003";
const LMD: &str = "4001";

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
    trading: &'a rules::TradingConstants,
    rooms: Vec<Room>,
    shortlist: BTreeMap<&'static str, Vec<(i64, usize)>>,
    gold_formula: Option<String>,
    exp_formula: Option<String>,
    reserve: i64,
    delivery_floor: i64,
    input_capacity: i64,
    manufact_drone_unit: i64,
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

fn ids(values: &Value) -> impl ExactSizeIterator<Item = i64> + '_ {
    values
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|v| v.as_i64().filter(|&n| n > 0).unwrap_or(-1))
}

fn room_ids(state: &mut PlayerState, slot: &str) -> Vec<i64> {
    state
        .get(&["building", "roomSlots", slot, "charInstIds"])
        .as_ref()
        .into_iter()
        .flat_map(ids)
        .collect()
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
        building::tick_elapsed(state, self.tick, ts, CURRENT_VERSION)?;
        Ok(())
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

pub(crate) enum Check {
    None,
    Proof(proof::Request),
    Exhaustive,
    Tree,
    Seat(String),
}

struct PlanningResources<'a> {
    package: &'a Package,
    production: Arc<building::ProductionTables>,
    clue: Arc<rules::clue::ClueConstants>,
}

impl<'a> PlanningResources<'a> {
    fn load(package: &'a Package) -> Result<Self> {
        let production = building::ProductionTables::load(package);
        ensure!(production.constants.is_some(), "内容包没有提供基建结算参数");
        ensure!(production.trading.is_some(), "内容包缺少贸易站规则");
        let clue = rules::clue::load_clue_constants(package)?;
        Ok(Self { package, production, clue })
    }

    fn tick(&self) -> BuildingTickResources<'_> {
        self.production.tick(Some(self.package), Some(&self.clue))
    }
}

pub(crate) fn solve(
    snapshot: &PlayerState,
    package: &Package,
    mut options: Options,
    with_details: bool,
    check: Check,
) -> Result<SolvedPlan> {
    let calendar = options.validate()?;
    ensure!(
        options.daily.is_empty() || matches!(&check, Check::None),
        "日常锁定、无人机保留量和操作权重不参与最优性核验"
    );
    let mut state = snapshot.fork();
    ensure!(
        state.contains(&["building"]) && state.uid().is_some(),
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
    ensure!(
        start < finish && finish <= horizon,
        "剩余时段已结束或超过计划范围"
    );
    let shifts = schedule::shifts(calendar, start, finish)?;
    let resources = PlanningResources::load(package)?;
    building::tick_elapsed(&mut state, resources.tick(), start, CURRENT_VERSION)?;
    let opening_drones = drone_balance(&mut state);
    let budget = if options.drain_natural_drones {
        i64::MAX
    } else {
        options.max_drones
    };
    if options.drain_natural_drones {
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
        let plan = options
            .orundum
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("库存保留线需要选定搓玉配方"))?;
        for (id, &floor) in &options.daily.material_floor {
            let stock = state.inventory_count(id);
            ensure!(
                (0..=stock).contains(&floor),
                "材料 {id} 现存 {stock}，无法保留 {floor}，请刷新后调整"
            );
            let available = stock - floor;
            let cap = plan.material_budget.entry(id.clone()).or_insert(available);
            *cap = (*cap).min(available);
        }
    }
    let starting_bars = state.inventory_count(GOLD_BAR).max(0);
    let mut model = Model::from_building(
        &resources,
        &options,
        &mut state,
        starting_bars,
        with_details,
    )?;
    let mut opening = state.fork();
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
    let search::SearchResult {
        baseline,
        best,
        evaluated,
    } = if let Check::Proof(request) = check {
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
    let replay = model
        .verify(&opening, &best, true)
        .map_err(|e| anyhow::anyhow!("planned actions failed offline replay: {e:#}"))?;
    if let Some((seat, initial)) = seat_check {
        reference = Some(reference::seat(&model, initial, &best, &seat)?);
    }
    if with_details {
        model
            .verify(&opening, &baseline, false)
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
        "droneCapacity": opening.get_i64(&["building", "status", "labor", "maxValue"]),
        "openingRooms": model.rooms.iter().map(|room| json!({
            "slot": room.id, "kind": room.kind, "seats": room.seats,
            "occupants": room_ids(&mut opening, &room.id),
            "formula": current_formula(&mut opening, &room.id)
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
