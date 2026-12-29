//! saveTime 和 tailTime 是相对值，已生产的 outputSolutionCnt 到收货时才入包。

mod settlement;
mod solution;
mod staffing;
mod warehouse;
mod work_time;

use settlement::merged_costs;
pub use settlement::{settle_manufacture, SettleOutcome};
pub use solution::{
    accelerate_solution, AccelerateSolutionOutcome, change_manufacture_solution,
    ChangeSolutionOutcome,
};
pub use staffing::staffing_timeline_enabled;
pub(crate) use staffing::{
    enable_staffing_timeline, idle, next_stop, paused_for_staffing, refresh_staffing_state,
};
use warehouse::fill_warehouse_capacity;
pub use warehouse::{backfill_warehouse_capacity, warehouse_available};
pub(crate) use warehouse::manufact_input_capacity;

use std::collections::HashMap;
use dtnext_rules_core::prelude::*;
use crate::item::Resource;
use crate::room::speed::{stable_points, work_ratio};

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
    if work.limit > 0 {
        let seconds = work_ratio(formula.work_left(work.limit, work.progress), speed)
            .ceil().clamp(0.0, elapsed as f64);
        work_time::advance(state, slot_id, formula, produced, seconds, process_point / speed)?;
    }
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
