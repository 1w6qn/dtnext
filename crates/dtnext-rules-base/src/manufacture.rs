//! saveTime 和 tailTime 是相对值，已生产的 outputSolutionCnt 到收货时才入包。

use std::collections::HashMap;
use dtnext_rules_core::prelude::*;
use crate::item::Resource;
use crate::room_speed::{stable_points, work_ratio};

mod reservation;

pub use reservation::has_manufacture_reservation;

pub use dtnext_rules_core::tables::BUILDING_TABLE;
pub const MANUFACT_FORMULAS_FIELD: &str = "ManufactFormulas";
pub const MANUFACT_DATA_FIELD: &str = "ManufactData";
pub const OUTPUT_CAPACITY_FIELD: &str = "OutputCapacity";

pub(crate) fn manufact_reduce_time_unit(package: &Package) -> Option<i64> {
    package.root(BUILDING_TABLE)?
        .i64("ManufactReduceTimeUnit").filter(|value| *value > 0)
}

/// 官服存档的 capacity 为基础仓容，1 至 3 级分别为 24、36、54。
pub fn manufact_capacity(package: &Package, level: i64) -> Option<i64> {
    crate::construction::facility_phase(package, MANUFACT_DATA_FIELD, level)?.i64(OUTPUT_CAPACITY_FIELD)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManufactCost {
    pub id: String,
    pub ty: String,
    pub count: i64,
}

impl ManufactCost {
    fn resource(&self) -> Resource<'_> {
        Resource::material(&self.id, self.ty == "GOLD")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManufactFormula {
    pub formula_id: String,
    pub item_id: String,
    pub count: i64,
    pub cost_point: i64,
    pub output_weight: i64,
    pub costs: Vec<ManufactCost>,
    pub require_rooms: Vec<crate::formula_unlock::RoomRequirement>,
    pub require_stages: Vec<crate::formula_unlock::StageRequirement>,
}

impl ManufactFormula {
    fn has_costs(&self) -> bool {
        self.costs.iter().any(|cost| cost.count > 0)
    }

    pub(crate) fn work_left(&self, batches: i64, progress: f64) -> f64 {
        let total = batches as f64 * self.cost_point as f64;
        stable_points(total - progress, total)
    }

    pub fn drone_cost(&self, state: &mut PlayerState, slot: &str, batches: i64, unit: i64) -> i64 {
        let work = self.work_left(batches, process_point(state, slot));
        crate::accrue::DroneCharge::needed(work, unit)
    }

    fn pending(&self, state: &mut PlayerState, slot: &str, at: i64) -> Pending {
        let remain = state.get_i64_or_zero(&path(slot, "remainSolutionCnt"));
        let capacity = warehouse_available(state, self, slot, at);
        Pending {
            remain,
            limit: remain.min(capacity.unwrap_or(remain)),
            warehouse_enabled: capacity.is_some(),
            progress: process_point(state, slot),
        }
    }
}

fn process_point(state: &mut PlayerState, slot: &str) -> f64 {
    state.get_f64(&path(slot, "processPoint")).unwrap_or_default()
}

struct Pending {
    remain: i64,
    limit: i64,
    warehouse_enabled: bool,
    progress: f64,
}

pub(crate) fn load_manufact_formulas(package: &Package) -> HashMap<String, ManufactFormula> {
    super::formula::load(
        package,
        MANUFACT_FORMULAS_FIELD,
        "skip malformed manufacture formula",
        |id, ty, count| Some(ManufactCost {
            id,
            ty: package.enum_name(crate::item::ITEM_TYPE_ENUM, ty)?.to_owned(),
            count,
        }),
        |fields, row| Some(ManufactFormula {
            formula_id: fields.formula_id,
            item_id: fields.item_id,
            count: fields.count,
            cost_point: row.i64("CostPoint")?,
            output_weight: row.i64("Weight")?,
            costs: fields.costs,
            require_rooms: fields.require_rooms,
            require_stages: fields.require_stages,
        }),
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ManufactureAccrual {
    pub produced: i64,
    pub output_solution_cnt: i64,
    pub remain_solution_cnt: i64,
    pub process_point: f64,
}

pub(crate) fn path<'a>(slot_id: &'a str, field: &'a str) -> [&'a str; 5] {
    ["building", "rooms", "MANUFACTURE", slot_id, field]
}

pub(crate) fn production_speed(state: &mut PlayerState, slot: &str) -> f64 {
    1.0 + state.get_f64(&["building", "rooms", "MANUFACTURE", slot, "buff", "speed"]).unwrap_or_default()
}

const WAREHOUSE_ENABLED_AT: &[&str] = &["building", "manufactureWarehouseAt"];

activation_switch!(WAREHOUSE_ENABLED_AT, warehouse_enabled, enable_warehouse);

/// 未启用施工仓容规则时仍按存档等级补齐。
pub fn backfill_warehouse_capacity(state: &mut PlayerState, package: &Package) -> RuleResult {
    fill_warehouse_capacity(state, package, false)
}

const CONSTRUCTION_WAREHOUSE_AT: &[&str] = &["building", "manufactureConstructionWarehouseAt"];

pub fn construction_warehouse_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONSTRUCTION_WAREHOUSE_AT).is_some()
}

/// 施工期间沿用旧级仓容；一级新建沿用建造入口预设的一级仓容。
pub fn enable_construction_warehouse(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult {
    fill_warehouse_capacity(state, package, true)?;
    crate::ext::ext_set_i64(state, CONSTRUCTION_WAREHOUSE_AT, now)?;
    Ok(())
}

fn fill_warehouse_capacity(state: &mut PlayerState, package: &Package, construction: bool) -> RuleResult {
    for slot in state.object_keys(&["building", "rooms", "MANUFACTURE"]).unwrap_or_default() {
        if state.get_str(&["building", "roomSlots", &slot, "roomId"]).as_deref() != Some("MANUFACTURE") {
            continue;
        }
        let cap = path(&slot, "capacity");
        let stored = state.get_i64(&cap).filter(|&value| value > 0);
        let level = state.get_i64_or_zero(&["building", "roomSlots", &slot, "level"]);
        let completed = if construction {
            let status = state.get_i64_or_zero(&["building", "roomSlots", &slot, "state"]);
            if status != 1 || level <= 1 {
                continue;
            }
            // v43 可能已经写入目标级默认值；保留其它显式配置和已入库产物。
            if stored.is_some() && stored != manufact_capacity(package, level) {
                continue;
            }
            crate::construction::completed_slot_level(status, level)
        } else if stored.is_none() {
            level
        } else {
            continue;
        };
        if let Some(value) = manufact_capacity(package, completed).filter(|&n| n > 0 && Some(n) != stored) {
            state.set_i64(&cap, value)?;
        }
    }
    Ok(())
}

/// 预计还能容纳的完整配方份数；旧存档语义或缺配置时不设仓容限制。
pub fn warehouse_available(
    state: &mut PlayerState,
    formula: &ManufactFormula,
    slot: &str,
    timestamp: i64,
) -> Option<i64> {
    warehouse_by_weight(state, slot, timestamp, formula.output_weight)
}

fn warehouse_by_weight(
    state: &mut PlayerState, slot: &str, timestamp: i64, weight: i64,
) -> Option<i64> {
    if crate::ext::ext_get_i64(state, WAREHOUSE_ENABLED_AT)? > timestamp
        || weight <= 0
    {
        return None;
    }
    let base = state
        .get_i64(&path(slot, "capacity"))
        .filter(|capacity| *capacity > 0)?;
    let bonus = state.get_i64_or_zero(&["building", "rooms", "MANUFACTURE", slot, "buff", "capacity"]);
    let stored = state.get_i64_or_zero(&path(slot, "outputSolutionCnt"))
        .max(0);
    Some(
        (base.saturating_add(bonus).max(0) / weight)
            .saturating_sub(stored)
            .max(0),
    )
}

pub(crate) fn idle(
    state: &mut PlayerState, package: &Package, slot: &str, now: i64,
) -> RuleResult<bool> {
    if state.get_i64(&path(slot, "state")) != Some(1)
        || state.get_i64_or_zero(&path(slot, "remainSolutionCnt")) <= 0
    {
        return Ok(true);
    }
    let weight = if let Some(entry) = reservation::read(state, slot)? {
        entry.formula().output_weight
    } else {
        state.get_str(&path(slot, "formulaId"))
            .and_then(|id| package.record(BUILDING_TABLE, MANUFACT_FORMULAS_FIELD, &id))
            .or_internal("生产中的制造站缺少对应配方")?
            .require_i64("Weight")?
    };
    Ok(warehouse_by_weight(state, slot, now, weight) == Some(0))
}

/// 只在满仓或排产耗尽时切段；下一段心情不再按工作费率扣除。
pub(crate) fn next_stop(
    state: &mut PlayerState, formulas: &HashMap<String, ManufactFormula>, cursor: i64,
) -> RuleResult<Option<i64>> {
    let mut next = None;
    for slot in state.object_keys(&["building", "rooms", "MANUFACTURE"]).unwrap_or_default() {
        let slot = slot.as_str();
        if state.get_i64(&path(slot, "state")) != Some(1) || paused_for_staffing(state, slot) {
            continue;
        }
        let Some(formula) = formula_for(state, formulas, slot)? else { continue };
        let work = formula.pending(state, slot, cursor);
        let speed = production_speed(state, slot);
        if work.limit <= 0 || formula.cost_point <= 0 || speed <= 0.0 {
            continue;
        }
        let last = state.get_i64(&path(slot, "lastUpdateTime")).unwrap_or(cursor);
        let points = formula.work_left(work.limit, work.progress);
        let stop = crate::accrue::production_boundary(last, cursor, points, speed);
        next = Some(next.map_or(stop, |at: i64| at.min(stop)));
    }
    Ok(next)
}

const STAFFING_TIMELINE: &[&str] = &["building", "manufactureStaffingSince"];

pub fn staffing_timeline_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, STAFFING_TIMELINE).is_some()
}

pub(crate) fn enable_staffing_timeline(state: &mut PlayerState, now: i64) -> RuleResult {
    crate::ext::ext_set_i64(state, STAFFING_TIMELINE, now)?;
    Ok(())
}

fn staffed(state: &mut PlayerState, slot_id: &str) -> bool {
    crate::room::room_members(state, slot_id).next().is_some()
}

/// state drives the native clock; the recipe and pending count preserve a paused plan.
/// Call after accruing under the old staffing. Finished batches and fractional work are untouched.
pub(crate) fn refresh_staffing_state(
    state: &mut PlayerState,
    slot_id: &str,
    now: i64,
) -> RuleResult<bool> {
    if !staffing_timeline_enabled(state)
        || state.get_str(&["building", "roomSlots", slot_id, "roomId"]).as_deref() != Some("MANUFACTURE")
    {
        return Ok(false);
    }
    let current = some_or!(state.get_i64(&path(slot_id, "state")), return Ok(false));
    let planned = state.get_i64(&path(slot_id, "remainSolutionCnt")).is_some_and(|count| count > 0)
        && state.get_str(&path(slot_id, "formulaId")).is_some_and(|id| !id.is_empty());
    let staffed = staffed(state, slot_id);
    if !staffed {
        set_field(state, slot_id, "completeWorkTime", -1)?;
    }
    // 进驻不能自动启动配方，停产后仍可领取已有产物。
    let desired = i64::from(staffed && (planned || current == 1));
    if current == desired {
        return Ok(false);
    }
    let anchor = state.get_i64(&path(slot_id, "lastUpdateTime")).unwrap_or(now).max(now);
    set_field(state, slot_id, "state", desired)?;
    set_field(state, slot_id, "lastUpdateTime", anchor)?;
    Ok(true)
}

pub(crate) fn paused_for_staffing(state: &mut PlayerState, slot_id: &str) -> bool {
    staffing_timeline_enabled(state) && !staffed(state, slot_id)
}

pub fn accrue_manufacture(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    ts: i64,
) -> RuleResult<ManufactureAccrual> {
    if state.get_i64_or_zero(&path(slot_id, "state")) != 1 {
        return Ok(ManufactureAccrual::default());
    }
    let formula = some_or!(formula_for(state, formulas, slot_id)?, return Ok(ManufactureAccrual::default()));
    accrue_manufacture_with(state, &formula, slot_id, ts)
}

pub fn accrue_manufacture_with(
    state: &mut PlayerState,
    formula: &ManufactFormula,
    slot_id: &str,
    ts: i64,
) -> RuleResult<ManufactureAccrual> {
    if state.get_str(&["building", "roomSlots", slot_id, "roomId"]).as_deref() != Some("MANUFACTURE")
        || state.get_i64(&path(slot_id, "state")) != Some(1)
        || formula.cost_point <= 0
    {
        return Ok(ManufactureAccrual::default());
    }
    let last_update = state
        .get_i64(&path(slot_id, "lastUpdateTime"))
        .unwrap_or(ts);
    let work = formula.pending(state, slot_id, last_update);
    if work.remain <= 0 {
        return Ok(ManufactureAccrual::default());
    }
    let elapsed = ts - last_update;
    if elapsed <= 0 {
        return Ok(ManufactureAccrual::default());
    }
    if paused_for_staffing(state, slot_id) {
        set_field(state, slot_id, "lastUpdateTime", ts)?;
        return Ok(ManufactureAccrual::default());
    }
    let speed = production_speed(state, slot_id);
    if speed <= 0.0 {
        return Ok(ManufactureAccrual::default());
    }

    let mut process_point = work.progress;
    let produced = if work.limit > 0 {
        process_point = stable_points(process_point + elapsed as f64 * speed, formula.cost_point as f64);
        let produced = (work_ratio(process_point, formula.cost_point as f64).floor() as i64).min(work.limit);
        if produced > 0 {
            let spent = produced as f64 * formula.cost_point as f64;
            process_point = stable_points(process_point - spent, spent).max(0.0);
        }
        if work.warehouse_enabled && produced == work.limit {
            // 满仓或计划耗尽之后的离线时间不应成为下一个方案的进度。
            process_point = 0.0;
        }
        produced
    } else {
        0
    };
    let output_solution_cnt = state.get_i64_or_zero(&path(slot_id, "outputSolutionCnt"))
        + produced;
    // 即便没有产出也推进时钟，否则下次会重复累计。
    set_field(state, slot_id, "lastUpdateTime", ts)?;
    store_progress(state, slot_id, process_point, produced, work.remain, output_solution_cnt)
}

fn store_progress(
    state: &mut PlayerState,
    slot_id: &str,
    process_point: f64,
    produced: i64,
    remain: i64,
    output_solution_cnt: i64,
) -> RuleResult<ManufactureAccrual> {
    let remain_solution_cnt = remain - produced;
    set_process_point(state, slot_id, process_point)?;
    if produced > 0 {
        reservation::mark_ready(state, slot_id, produced)?;
        set_field(state, slot_id, "remainSolutionCnt", remain_solution_cnt)?;
        set_field(state, slot_id, "outputSolutionCnt", output_solution_cnt)?;
    }
    Ok(ManufactureAccrual {
        produced,
        output_solution_cnt,
        remain_solution_cnt,
        process_point,
    })
}

pub(crate) fn manufact_input_capacity(package: &Package) -> Option<i64> {
    package.root(BUILDING_TABLE)?
        .i64("ManufactInputCapacity").filter(|value| *value > 0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ManufacturedProduct {
    batches: i64,
    item_id: String,
    count: i64,
    costs: Vec<ManufactCost>,
    seconds: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettleOutcome {
    pub rooms: usize,
    /// 实际补满计划的制造站数量；客户端用正值决定是否显示补货提示。
    pub supplemented_rooms: usize,
    products: Vec<ManufacturedProduct>,
}

impl SettleOutcome {
    pub fn batches(&self) -> i64 {
        self.products
            .iter()
            .fold(0i64, |sum, product| sum.saturating_add(product.batches))
    }

    fn record(&self, state: &mut PlayerState, package: Option<&Package>, now: i64) -> RuleResult {
        let batches = self.batches();
        if batches == 0 {
            return Ok(());
        }
        crate::medal::record_manufacture(state, batches)?;
        if let Some(package) = package {
            let spent_gold = self
                .products
                .iter()
                .flat_map(|product| &product.costs)
                .filter(|cost| cost.ty == "GOLD")
                .fold(0i64, |sum, cost| sum.saturating_add(cost.count));
            crate::mission::mission_only::record_gold(state, package, now, spent_gold)?;
            let gained = self
                .products
                .iter()
                .map(|product| (product.item_id.clone(), product.count))
                .collect::<Vec<_>>();
            crate::mission::on_manufacture_settle(state, package, now, &gained, batches)?;
            crate::medal::settle_manufacture_medals(state, package, now)?;
        }
        for product in &self.products {
            if let Some(seconds) = product.seconds {
                crate::building_report::assist_report_add_manufacture(
                    state,
                    now,
                    &product.item_id,
                    product.count,
                    seconds,
                )?;
            }
        }
        Ok(())
    }
}

fn set_field(state: &mut PlayerState, slot_id: &str, field: &str, value: i64) -> RuleResult {
    state.set_i64(&path(slot_id, field), value)?;
    Ok(())
}

fn set_process_point(state: &mut PlayerState, slot_id: &str, value: f64) -> RuleResult {
    state.set_value(&path(slot_id, "processPoint"), Value::from(value))?;
    Ok(())
}

pub(crate) fn formula_for(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
) -> RuleResult<Option<ManufactFormula>> {
    if let Some(reservation) = reservation::read(state, slot_id)? {
        return Ok(Some(reservation.formula()));
    }
    Ok(state.get_str(&path(slot_id, "formulaId"))
        .filter(|id| !id.is_empty())
        .and_then(|id| formulas.get(&id).cloned()))
}

pub fn settle_manufacture(
    state: &mut PlayerState,
    package: Option<&Package>,
    formulas: &HashMap<String, ManufactFormula>,
    room_slot_ids: &[String],
    supplement: i64,
    input_capacity: i64,
    ts: i64,
) -> RuleResult<SettleOutcome> {
    let mut out = SettleOutcome {
        rooms: room_slot_ids.len(),
        ..SettleOutcome::default()
    };
    for slot_id in room_slot_ids {
        if state.get(&path(slot_id, "state")).is_none() {
            continue;
        }
        let harvested = collect_room(state, formulas, slot_id, ts, &mut out)?;
        if reset_room_after_settle(
            state,
            formulas,
            slot_id,
            supplement,
            harvested,
            input_capacity.max(1),
            ts,
        )? {
            out.supplemented_rooms += 1;
        }
    }
    out.record(state, package, ts)?;
    Ok(out)
}

fn merged_costs(costs: impl IntoIterator<Item = ManufactCost>) -> RuleResult<Vec<ManufactCost>> {
    let mut merged: Vec<ManufactCost> = Vec::new();
    for cost in costs.into_iter().filter(|cost| cost.count > 0) {
        // 预留记录保留同一资源首次出现的原始类型、物品 ID 和顺序。
        let previous = merged.iter_mut().find(|previous| previous.resource() == cost.resource());
        if let Some(previous) = previous {
            previous.count = previous
                .count
                .checked_add(cost.count).or_internal("制造配方成本溢出")?;
        } else {
            merged.push(cost);
        }
    }
    Ok(merged)
}

fn collect_room(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    now: i64,
    out: &mut SettleOutcome,
) -> RuleResult<i64> {
    accrue_manufacture(state, formulas, slot_id, now)?;
    let harvested = state.get_i64_or_zero(&path(slot_id, "outputSolutionCnt"));
    if harvested <= 0 {
        return Ok(harvested);
    }
    let formula = some_or!(formula_for(state, formulas, slot_id)?, return Ok(harvested));
    let mut costs = merged_costs(formula.costs)?;
    let mut prepaid = reservation::read(state, slot_id)?;
    let batches = if prepaid.is_some() {
        harvested
    } else {
        crate::formula::affordable_batches(state, harvested, costs.iter().map(|cost| (cost.resource(), cost.count)))
    };
    let count = formula
        .count
        .max(0).checked_mul(batches).or_internal("制造产出数量溢出")?;
    for cost in &mut costs {
        cost.count = cost.count.checked_mul(batches).or_internal("制造消耗数量溢出")?;
    }
    let product = Resource::Inventory(&formula.item_id);
    let product_input = if prepaid.is_some() {
        0
    } else {
        costs.iter()
            .find(|cost| cost.resource() == product)
            .map_or(0, |cost| cost.count)
    };
    product.balance(state)
        .checked_sub(product_input)
        .and_then(|balance| balance.checked_add(count)).or_internal("制造产出库存溢出")?;
    if batches < harvested {
        // 普通收货继续排产未支付的批次。换方与取消按新计划覆盖剩余份数。
        let remain = state.get_i64_or_zero(&path(slot_id, "remainSolutionCnt"));
        let remain = remain.checked_add(harvested - batches).or_internal("制造排产份数溢出")?;
        set_field(state, slot_id, "remainSolutionCnt", remain)?;
    }
    if batches > 0 {
        if let Some(entry) = prepaid.as_mut() {
            entry.ready = 0;
            reservation::write(state, slot_id, entry)?;
            set_field(state, slot_id, "outputSolutionCnt", 0)?;
        } else {
            crate::item::pay_materials(
                state, None,
                costs.iter().map(|cost| (cost.id.as_str(), cost.ty == "GOLD", cost.count)),
            )?;
        }
        let speed = production_speed(state, slot_id);
        // 副手报告按旧配方和收货时的有效速度，累计各生产线实际投入的秒数。
        let seconds = (count > 0 && formula.cost_point > 0 && speed > 0.0)
            .then(|| (batches as f64 * formula.cost_point as f64 / speed).round() as i64);
        product.credit(state, count)?;
        out.products.push(ManufacturedProduct {
            batches,
            item_id: formula.item_id,
            count,
            costs,
            seconds,
        });
    } else {
        // 首次收货即使材料不足，已接管的产物库存会记录零余额。
        product.credit(state, 0)?;
    }
    Ok(harvested)
}

fn reset_room_after_settle(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    supplement: i64,
    harvested: i64,
    input_capacity: i64,
    ts: i64,
) -> RuleResult<bool> {
    let remain = state.get_i64_or_zero(&path(slot_id, "remainSolutionCnt"));
    let restocked = harvested > 0
        && supplement > 0
        && remain < input_capacity
        && formula_for(state, formulas, slot_id)?
            .is_some_and(|formula| !formula.has_costs());
    if restocked {
        set_field(state, slot_id, "remainSolutionCnt", input_capacity)?;
        if remain <= 0 {
            set_process_point(state, slot_id, 0.0)?;
            set_field(state, slot_id, "completeWorkTime", -1)?;
        }
    }
    if restocked || remain > 0 {
        set_field(state, slot_id, "outputSolutionCnt", 0)?;
        set_field(state, slot_id, "lastUpdateTime", ts)?;
        return Ok(restocked);
    }
    write_plan(state, slot_id, ts, None, false)?;
    if has_manufacture_reservation(state, slot_id) {
        reservation::clear(state, slot_id)?;
    }
    Ok(false)
}

fn write_plan(
    state: &mut PlayerState, slot_id: &str, ts: i64, plan: Option<(&str, i64)>, keep_progress: bool,
) -> RuleResult {
    let running = plan.is_some() && !paused_for_staffing(state, slot_id);
    let (formula_id, count) = plan.unwrap_or(("", 0));
    set_field(state, slot_id, "state", i64::from(running))?;
    state.set_value(&path(slot_id, "formulaId"), Value::from(formula_id))?;
    set_field(state, slot_id, "lastUpdateTime", ts)?;
    set_field(state, slot_id, "completeWorkTime", -1)?;
    set_field(state, slot_id, "remainSolutionCnt", count)?;
    set_field(state, slot_id, "outputSolutionCnt", 0)?;
    if !keep_progress {
        set_process_point(state, slot_id, 0.0)?;
    }
    Ok(())
}

/// 更换制造方案的结果（对应客户端响应的 change 字段，抓包恒 false）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChangeSolutionOutcome {
    pub found: bool,
    pub accepted: bool,
    pub settlement: SettleOutcome,
}

/// PC 用空配方和零份量表示取消排产。
pub fn change_manufacture_solution(
    player: &mut PlayerState,
    package: Option<&Package>,
    formulas: &HashMap<String, ManufactFormula>,
    room_slot_id: &str,
    target_formula_id: &str,
    solution_count: i64,
    input_capacity: i64,
    ts: i64,
) -> RuleResult<ChangeSolutionOutcome> {
    // 切换失败须一并撤销收货、退款和时间推进。
    let mut staged = player.fork();
    let state = &mut staged;
    let mut out = ChangeSolutionOutcome::default();
    if state.get(&path(room_slot_id, "state")).is_none()
        || state.get_str(&["building", "roomSlots", room_slot_id, "roomId"]).as_deref() != Some("MANUFACTURE")
    {
        return Ok(out);
    }
    out.found = true;
    let cancel = target_formula_id.is_empty() && solution_count == 0;
    let count = solution_count.clamp(0, input_capacity.max(1));
    let same = state.get_str(&path(room_slot_id, "formulaId")).as_deref() == Some(target_formula_id);
    let had_prepaid = has_manufacture_reservation(state, room_slot_id);
    let target = if cancel {
        None
    } else {
        let target = if same && had_prepaid {
            formula_for(state, formulas, room_slot_id)?
        } else {
            let checked = formulas.get(target_formula_id).filter(|target| {
                crate::formula_unlock::requirements_satisfied(state, &target.require_rooms, &target.require_stages)
            });
            checked.cloned()
        };
        let Some(target) = target else { return Ok(out); };
        if count == 0 {
            return Ok(out);
        }
        Some(target)
    };
    let legacy_paid = !had_prepaid && formula_for(state, formulas, room_slot_id)?
        .is_some_and(|formula| formula.has_costs());
    out.settlement.rooms = 1;
    collect_room(state, formulas, room_slot_id, ts, &mut out.settlement)?;
    let old = reservation::read(state, room_slot_id)?;
    let has_remaining = state.get_i64_or_zero(&path(room_slot_id, "remainSolutionCnt")) > 0;
    let still_legacy = legacy_paid && has_remaining;
    let new = match target.as_ref() {
        Some(formula) if !still_legacy && formula.has_costs() => {
            Some(reservation::Reservation::new(formula, count)?)
        }
        _ => None,
    };
    if !reservation::exchange(state, old.as_ref(), new.as_ref())? {
        return Ok(ChangeSolutionOutcome { found: true, ..ChangeSolutionOutcome::default() });
    }
    // 同配方改份数不重开正在加工的一份，免费配方没有预付记录。
    let plan = (!cancel).then_some((target_formula_id, count));
    write_plan(state, room_slot_id, ts, plan, same && !cancel && has_remaining)?;
    if let Some(entry) = new.as_ref() {
        reservation::write(state, room_slot_id, entry)?;
    } else if old.is_some() {
        reservation::clear(state, room_slot_id)?;
    }
    out.settlement.record(state, package, ts)?;
    *player = staged;
    out.accepted = true;
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AccelerateSolutionOutcome {
    pub applied: bool,
    pub slot_id: String,
    pub drone_cost: i64,
    pub produced: i64,
    pub remain: i64,
    pub labor_left: i64,
}

/// 省略数量只完成当前一份，显式零或负数不扣费。
pub fn accelerate_solution(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    cost: Option<i64>,
    reduce_time_unit: i64,
    ts: i64,
) -> RuleResult<AccelerateSolutionOutcome> {
    let mut out = AccelerateSolutionOutcome {
        slot_id: slot_id.to_string(),
        ..AccelerateSolutionOutcome::default()
    };
    if state.get_i64(&path(slot_id, "state")) != Some(1) {
        return Ok(out);
    }
    let formula = some_or!(formula_for(state, formulas, slot_id)?, return Ok(out));
    if paused_for_staffing(state, slot_id) || formula.cost_point <= 0 || cost.is_some_and(|n| n <= 0) {
        return Ok(out);
    }
    accrue_manufacture_with(state, &formula, slot_id, ts)?;
    let work = formula.pending(state, slot_id, ts);
    if work.limit <= 0 {
        return Ok(out);
    }
    let target = if cost.is_some() { work.limit } else { 1 };
    let left = formula.work_left(target, work.progress);
    let Ok(charge) = crate::accrue::DroneCharge::plan(state, left, reduce_time_unit.max(1), cost) else {
        return Ok(out);
    };
    let points = formula.cost_point as f64;
    let total = work.progress + charge.work;
    let produced = (work_ratio(total, points).floor() as i64).clamp(0, target);
    let next = if produced == work.limit || cost.is_none() {
        0.0
    } else {
        stable_points(total - produced as f64 * points, total).max(0.0)
    };
    let output = state.get_i64_or_zero(&path(slot_id, "outputSolutionCnt"))
        .checked_add(produced).or_internal("制造产出数量溢出")?;
    out.labor_left = charge.spend(state)?;
    let accrual = store_progress(state, slot_id, next, produced, work.remain, output)?;
    set_field(state, slot_id, "lastUpdateTime", ts)?;
    out.applied = true;
    out.drone_cost = charge.cost;
    out.produced = produced;
    out.remain = accrual.remain_solution_cnt;
    Ok(out)
}
