//! 制造站生产累计（M2 第二切片）：时间推进 `processPoint` / `outputSolutionCnt`。
//!
//! 语义对齐 DoctorateTs `app/game/modules/building/logic/manufacture.ts` 的 `_accrueManufacture`：
//! - 有效速度 = 1 + room.buff.speed（存档里由客户端/服务端回写的线格式字段）；
//! - 每次 sync 用房间自维护的 `lastUpdateTime` 算流逝（存档的 saveTime/tailTime 是相对值，不可用）；
//! - `processPoint += elapsed × 有效速度`，每满配方 `costPoint` 产出 1 方案，按 `remainSolutionCnt` 钳制；
//! - 产出记到 `outputSolutionCnt`，等客户端调用结算端点时才真正入包（本切片不结算）。
//!
//! 配方来自内容包 `building_data.ManufactFormulas`（14 条）。数据缺失时调用方应退回
//! "只维持未来倒计时"的旧行为（见 dtnext-shard 的 building::tick）。

use std::collections::HashMap;

use dtnext_data::{record::Record, Package};
use dtnext_state::PlayerState;

use crate::RuleError;

mod reservation;

pub(crate) fn has_manufacture_reservation(state: &mut PlayerState, slot: &str) -> bool {
    reservation::exists(state, slot)
}

/// 制造配方所在表与容器字段（manifest 里的字段名）。
pub const BUILDING_TABLE: &str = "building_data";
pub const MANUFACT_FORMULAS_FIELD: &str = "ManufactFormulas";
/// 物品类型枚举名（与 item_table 相同）。
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
/// building_data 的根记录类名。
pub const BUILDING_DATA_CLASS: &str = "clz_Torappu_BuildingData";
/// 加速单位（秒/架无人机）缺省值；官方 `building_data.ManufactReduceTimeUnit = 180`。
pub const DEFAULT_MANUFACT_REDUCE_TIME_UNIT: i64 = 180;
/// 制造站基础容量所在的房间 bean 与相位字段。
pub const MANUFACT_DATA_FIELD: &str = "ManufactData";
pub const OUTPUT_CAPACITY_FIELD: &str = "OutputCapacity";

/// 读内容包 `building_data.ManufactReduceTimeUnit`（缺失/非法时用缺省 180）。
pub fn manufact_reduce_time_unit(package: &Package) -> i64 {
    package
        .root_record(BUILDING_TABLE, BUILDING_DATA_CLASS)
        .and_then(|root| root.i64("ManufactReduceTimeUnit"))
        .filter(|unit| *unit > 0)
        .unwrap_or(DEFAULT_MANUFACT_REDUCE_TIME_UNIT)
}

/// 制造站某一级的仓库基础容量（`building_data.ManufactData.Phases[level-1].OutputCapacity`）。
///
/// 官服存档把基础容量落在 `building.rooms.MANUFACTURE.<slot>.capacity`（1/2/3 级 = 24/36/54），
/// 客户端据此显示仓库容量；缺表/缺字段返回 None（调用方不投影）。
pub fn manufact_capacity(package: &Package, level: i64) -> Option<i64> {
    if level < 1 {
        return None;
    }
    package
        .root_record(BUILDING_TABLE, BUILDING_DATA_CLASS)?
        .table(MANUFACT_DATA_FIELD)?
        .list("Phases")?
        .table((level - 1) as usize)?
        .i64(OUTPUT_CAPACITY_FIELD)
}

/// 配方的一条材料/金币成本。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManufactCost {
    pub id: String,
    /// ItemType 枚举名（MATERIAL / GOLD / ...）。
    pub ty: String,
    pub count: i64,
}

/// 一条制造配方（只保留生产结算需要的字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManufactFormula {
    pub formula_id: String,
    pub item_id: String,
    /// 产出一份方案的物品数量。
    pub count: i64,
    /// 一份方案所需生产点数。
    pub cost_point: i64,
    /// 每份配方产物占用的制造站仓容（building_data.Weight）。
    pub output_weight: i64,
    pub costs: Vec<ManufactCost>,
    /// 解锁要求（`RequireRooms`；RoomId 是 RoomType 位标志）；空 = 无要求。
    pub require_rooms: Vec<crate::formula_unlock::RoomRequirement>,
    /// 解锁要求（`RequireStages`；通关星数 ≥ rank）；空 = 无要求。
    pub require_stages: Vec<crate::formula_unlock::StageRequirement>,
}

/// 读入全部制造配方；内容包缺失/损坏时返回空表（调用方退回旧行为）。
pub fn load_manufact_formulas(package: &Package) -> HashMap<String, ManufactFormula> {
    let mut out = HashMap::new();
    let Some(table) = package.table(BUILDING_TABLE) else {
        return out;
    };
    let Some(container) = table.containers.get(MANUFACT_FORMULAS_FIELD) else {
        return out;
    };
    let Some(class_name) = container.class.as_deref() else {
        return out;
    };
    let Some(class) = package.schema.class(class_name) else {
        return out;
    };
    let Some(index) = table.indexes.get(MANUFACT_FORMULAS_FIELD) else {
        return out;
    };
    let Some(fbo) = table.fbo.as_ref() else {
        return out;
    };
    for (key, offset) in index.iter() {
        let Some(record) = Record::new(fbo, offset as usize, class, &package.schema) else {
            continue;
        };
        if let Some(formula) = parse_formula(package, &record) {
            out.insert(formula.formula_id.clone(), formula);
        } else if let Ok(key) = std::str::from_utf8(key) {
            tracing::warn!(formula_id = key, "skip malformed manufacture formula");
        }
    }
    out
}

fn parse_formula(package: &Package, record: &Record<'_>) -> Option<ManufactFormula> {
    let formula_id = record.str("FormulaId")?.to_string();
    let item_id = record.str("ItemId")?.to_string();
    let mut costs = Vec::new();
    if let Some(list) = record.list("Costs") {
        for i in 0..list.len() {
            let Some(bundle) = list.table(i) else {
                continue;
            };
            let Some(id) = bundle.str("Id") else {
                continue;
            };
            let ty_num = bundle.i64("Type").unwrap_or(0);
            let ty = package
                .enum_name(ITEM_TYPE_ENUM, ty_num)
                .unwrap_or("MATERIAL")
                .to_string();
            costs.push(ManufactCost {
                id: id.to_string(),
                ty,
                count: bundle.i64("Count").unwrap_or(0),
            });
        }
    }
    Some(ManufactFormula {
        formula_id,
        item_id,
        count: record.i64("Count").unwrap_or(1),
        cost_point: record.i64("CostPoint").unwrap_or(0),
        output_weight: record.i64("Weight").unwrap_or(0),
        costs,
        require_rooms: crate::formula_unlock::parse_room_requirements(record),
        require_stages: crate::formula_unlock::parse_stage_requirements(record),
    })
}

/// 一次生产累计的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ManufactureAccrual {
    /// 本次新产出的方案数（已按计划剩余数钳制）。
    pub produced: i64,
    /// 累计未结算的产出方案数（房间 outputSolutionCnt）。
    pub output_solution_cnt: i64,
    /// 计划剩余数（房间 remainSolutionCnt）。
    pub remain_solution_cnt: i64,
    /// 累计生产点数（房间 processPoint）。
    pub process_point: f64,
}

fn path<'a>(slot_id: &'a str, field: &'a str) -> [&'a str; 5] {
    ["building", "rooms", "MANUFACTURE", slot_id, field]
}

fn get_str(state: &mut PlayerState, slot_id: &str, field: &str) -> Option<String> {
    state
        .get(&path(slot_id, field))
        .and_then(|value| value.as_str().map(str::to_string))
}

const WAREHOUSE_ENABLED_AT: &[&str] = &["building", "manufactureWarehouseAt"];

pub fn warehouse_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, WAREHOUSE_ENABLED_AT).is_some()
}

pub fn enable_warehouse(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !warehouse_enabled(state) {
        crate::ext::ext_set_i64(state, WAREHOUSE_ENABLED_AT, now)?;
    }
    Ok(())
}

/// v43 的补齐口径；重放该版本时仍按存档等级处理。
pub fn backfill_warehouse_capacity(
    state: &mut PlayerState, package: &Package,
) -> Result<(), RuleError> {
    for slot in state.object_keys(&["building", "rooms", "MANUFACTURE"]).unwrap_or_default() {
        let room = ["building", "roomSlots", slot.as_str()];
        if state.get_str(&[room[0], room[1], room[2], "roomId"]).as_deref() != Some("MANUFACTURE") {
            continue;
        }
        let cap = path(&slot, "capacity");
        if state.get_i64(&cap).is_some_and(|value| value > 0) {
            continue;
        }
        let level = state.get_i64(&[room[0], room[1], room[2], "level"]).unwrap_or(0);
        if let Some(value) = manufact_capacity(package, level).filter(|&value| value > 0) {
            state.set_i64(&cap, value)?;
        }
    }
    Ok(())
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
) -> Result<(), RuleError> {
    let mut slots = state.object_keys(&["building", "rooms", "MANUFACTURE"]).unwrap_or_default();
    slots.sort_unstable();
    for slot in slots {
        let room = ["building", "roomSlots", slot.as_str()];
        if state.get_str(&[room[0], room[1], room[2], "roomId"]).as_deref() != Some("MANUFACTURE") {
            continue;
        }
        let slot_state = state.get_i64(&[room[0], room[1], room[2], "state"]).unwrap_or_default();
        let level = state.get_i64(&[room[0], room[1], room[2], "level"]).unwrap_or_default();
        if slot_state != 1 || level <= 1 {
            continue;
        }
        let cap = path(&slot, "capacity");
        let stored = state.get_i64(&cap).filter(|&value| value > 0);
        let target = manufact_capacity(package, level).filter(|&value| value > 0);
        // v43 可能已经写入目标级默认值；保留其它显式配置和已入库产物。
        if stored.is_some() && stored != target {
            continue;
        }
        let completed = crate::construction::completed_slot_level(slot_state, level);
        if let Some(value) = manufact_capacity(package, completed).filter(|&value| value > 0) {
            if stored != Some(value) {
                state.set_i64(&cap, value)?;
            }
        }
    }
    crate::ext::ext_set_i64(state, CONSTRUCTION_WAREHOUSE_AT, now)?;
    Ok(())
}

/// 预计还能容纳的完整配方份数；旧存档语义或缺配置时不设仓容限制。
pub fn warehouse_available(
    state: &mut PlayerState,
    formula: &ManufactFormula,
    slot: &str,
    timestamp: i64,
) -> Option<i64> {
    if crate::ext::ext_get_i64(state, WAREHOUSE_ENABLED_AT)? > timestamp
        || formula.output_weight <= 0
    {
        return None;
    }
    let base = state
        .get_i64(&path(slot, "capacity"))
        .filter(|capacity| *capacity > 0)?;
    let bonus = state
        .get_i64(&["building", "rooms", "MANUFACTURE", slot, "buff", "capacity"])
        .unwrap_or(0);
    let stored = state
        .get_i64(&path(slot, "outputSolutionCnt"))
        .unwrap_or(0)
        .max(0);
    Some(
        (base.saturating_add(bonus).max(0) / formula.output_weight)
            .saturating_sub(stored)
            .max(0),
    )
}

/// 推进一个制造站槽位的生产（只写玩家状态，不结算物品）。
///
/// 返回累计结果；房间未运行/配方未知/数据非法时返回默认值且不改状态。
const STAFFING_TIMELINE: &[&str] = &["building", "manufactureStaffingSince"];

pub(crate) fn staffing_timeline_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, STAFFING_TIMELINE).is_some()
}

pub(crate) fn enable_staffing_timeline(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, STAFFING_TIMELINE, now)?;
    Ok(())
}

fn staffed(state: &mut PlayerState, slot_id: &str) -> bool {
    state
        .get(&["building", "roomSlots", slot_id, "charInstIds"])
        .as_ref()
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .any(|id| id.as_i64().is_some_and(|id| id > 0))
}

/// state drives the native clock; the recipe and pending count preserve a paused plan.
/// Call after accruing under the old staffing. Finished batches and fractional work are untouched.
pub(crate) fn refresh_staffing_state(
    state: &mut PlayerState,
    slot_id: &str,
    now: i64,
) -> Result<bool, RuleError> {
    if !staffing_timeline_enabled(state)
        || state.get_str(&["building", "roomSlots", slot_id, "roomId"]).as_deref() != Some("MANUFACTURE")
    {
        return Ok(false);
    }
    let Some(current) = state.get_i64(&path(slot_id, "state")) else {
        return Ok(false);
    };
    let planned = state.get_i64(&path(slot_id, "remainSolutionCnt")).is_some_and(|count| count > 0)
        && get_str(state, slot_id, "formulaId").is_some_and(|id| !id.is_empty());
    let staffed = staffed(state, slot_id);
    if !staffed {
        set_field(state, slot_id, "completeWorkTime", -1)?;
    }
    // Keep an already settled, staffed slot out of the timer path; merely occupying a room
    // cannot start a recipe. A previously finished buffer remains harvestable in STOP.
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
) -> Result<ManufactureAccrual, RuleError> {
    if state.get_i64(&path(slot_id, "state")).unwrap_or(0) != 1 {
        return Ok(ManufactureAccrual::default());
    }
    let Some(formula) = formula_for(state, formulas, slot_id)? else {
        return Ok(ManufactureAccrual::default());
    };
    accrue_manufacture_with(state, &formula, slot_id, ts)
}

/// 同 accrue_manufacture，但配方已由调用方取得（避免与状态借用冲突）。
pub fn accrue_manufacture_with(
    state: &mut PlayerState,
    formula: &ManufactFormula,
    slot_id: &str,
    ts: i64,
) -> Result<ManufactureAccrual, RuleError> {
    if state.get_str(&["building", "roomSlots", slot_id, "roomId"]).as_deref() != Some("MANUFACTURE") {
        return Ok(ManufactureAccrual::default());
    }
    if state.get_i64(&path(slot_id, "state")).unwrap_or(0) != 1 {
        return Ok(ManufactureAccrual::default());
    }
    if formula.cost_point <= 0 {
        return Ok(ManufactureAccrual::default());
    }
    let remain = state
        .get_i64(&path(slot_id, "remainSolutionCnt"))
        .unwrap_or(0);
    if remain <= 0 {
        return Ok(ManufactureAccrual::default());
    }
    let last_update = state
        .get_i64(&path(slot_id, "lastUpdateTime"))
        .unwrap_or(ts);
    let elapsed = ts - last_update;
    if elapsed <= 0 {
        return Ok(ManufactureAccrual::default());
    }
    if paused_for_staffing(state, slot_id) {
        // Consume the idle interval without filling any of the paused recipe's work.
        set_field(state, slot_id, "lastUpdateTime", ts)?;
        return Ok(ManufactureAccrual::default());
    }
    let speed_bonus = state
        .get(&path(slot_id, "buff"))
        .and_then(|buff| buff.get("speed").and_then(|v| v.as_f64()))
        .unwrap_or(0.0);
    let speed = 1.0 + speed_bonus;
    if speed <= 0.0 {
        return Ok(ManufactureAccrual::default());
    }

    let mut process_point = state
        .get(&path(slot_id, "processPoint"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let availability = warehouse_available(state, formula, slot_id, last_update);
    let work_limit = remain.min(availability.unwrap_or(remain));
    let produced = if work_limit > 0 {
        process_point += (elapsed as f64) * speed;
        let produced = ((process_point / formula.cost_point as f64).floor() as i64).min(work_limit);
        if produced > 0 {
            process_point -= produced as f64 * formula.cost_point as f64;
        }
        if availability.is_some() && produced == work_limit {
            // 满仓或计划耗尽之后的离线时间不应成为下一个方案的进度。
            process_point = 0.0;
        }
        produced
    } else {
        0
    };
    let output_solution_cnt = state
        .get_i64(&path(slot_id, "outputSolutionCnt"))
        .unwrap_or(0)
        + produced;
    let remain_solution_cnt = remain - produced;

    // 流逝时间必须落盘（即便本次没有产出），否则下次会重复累计。
    state.set_i64(&path(slot_id, "lastUpdateTime"), ts)?;
    state.set_value(
        &path(slot_id, "processPoint"),
        serde_json::Value::from(process_point),
    )?;
    if produced > 0 {
        reservation::mark_ready(state, slot_id, produced)?;
        state.set_i64(&path(slot_id, "remainSolutionCnt"), remain_solution_cnt)?;
        state.set_i64(&path(slot_id, "outputSolutionCnt"), output_solution_cnt)?;
    }
    Ok(ManufactureAccrual {
        produced,
        output_solution_cnt,
        remain_solution_cnt,
        process_point,
    })
}

/// 制造站单次排产份数上限缺省值（官方 building_data 实测 99）。
pub const MANUFACT_INPUT_CAPACITY: i64 = 99;

/// 读 building_data.ManufactInputCapacity；缺表/非法值回退 99。
pub fn manufact_input_capacity(package: &Package) -> i64 {
    package
        .root_record(BUILDING_TABLE, BUILDING_DATA_CLASS)
        .and_then(|root| root.i64("ManufactInputCapacity"))
        .filter(|value| *value > 0)
        .unwrap_or(MANUFACT_INPUT_CAPACITY)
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

    fn record(
        &self,
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
    ) -> Result<(), RuleError> {
        let batches = self.batches();
        if batches == 0 {
            return Ok(());
        }
        crate::medal_progress::record_manufacture(state, batches);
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
            crate::mission_on_manufacture_settle(state, package, now, &gained, batches)?;
            crate::medal_progress::settle_event_counter_medals(
                state,
                package,
                now,
                "BuildingManufactureProductTimes",
            )?;
        }
        for product in &self.products {
            if let Some(seconds) = product.seconds {
                crate::building_report::assist_report_add_manufacture(
                    state,
                    now,
                    &product.item_id,
                    product.count,
                    seconds,
                );
            }
        }
        Ok(())
    }
}

fn gold_of(state: &mut PlayerState) -> i64 {
    state.get_i64(&["status", "gold"]).unwrap_or(0)
}

fn set_field(
    state: &mut PlayerState,
    slot_id: &str,
    field: &str,
    value: i64,
) -> Result<(), RuleError> {
    state.set_i64(&path(slot_id, field), value)?;
    Ok(())
}

fn set_process_point(state: &mut PlayerState, slot_id: &str, value: f64) -> Result<(), RuleError> {
    state.set_value(
        &path(slot_id, "processPoint"),
        serde_json::Value::from(value),
    )?;
    Ok(())
}

/// 取房间当前配方（克隆一份，避免与 state 的可变借用冲突）。
pub(crate) fn formula_for(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
) -> Result<Option<ManufactFormula>, RuleError> {
    if let Some(reservation) = reservation::read(state, slot_id)? {
        return Ok(Some(reservation.formula()));
    }
    Ok(get_str(state, slot_id, "formulaId")
        .filter(|id| !id.is_empty())
        .and_then(|id| formulas.get(&id).cloned()))
}

/// 制造站结算：把 outputSolutionCnt 换成物品入包、扣材料/金币，然后重置房间状态。
///
/// 对齐 DoctorateTs settleManufacture + _settleManufactureInternal：
/// - 先 accrue_manufacture 把到 ts 为止的产出累计进来；
/// - 产出：formula.itemId × count × outputSolutionCnt 直写 inventory；
/// - 消耗：costs（GOLD 扣 status.gold，其余扣 inventory），材料不足按可承担份数部分结算；
/// - 结算后：启用补货且实际收取免费配方 → 排产补至内容包上限，保留下份正在加工的进度；
///   其余 remainSolutionCnt>0 → 只清空 output，保留配方与部分进度；
///   否则停止房间（state=0、formulaId=""、倒计时 -1、各计数归零）。
pub fn settle_manufacture(
    state: &mut PlayerState,
    package: Option<&Package>,
    formulas: &HashMap<String, ManufactFormula>,
    room_slot_ids: &[String],
    supplement: i64,
    input_capacity: i64,
    ts: i64,
) -> Result<SettleOutcome, RuleError> {
    let mut out = SettleOutcome {
        rooms: room_slot_ids.len(),
        ..SettleOutcome::default()
    };
    for slot_id in room_slot_ids {
        if state.get(&path(slot_id, "state")).is_none() {
            // 未知/非法 slotId：跳过而不是 500（参考实现同样防御）。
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

fn merged_costs(costs: impl IntoIterator<Item = ManufactCost>) -> Result<Vec<ManufactCost>, RuleError> {
    let mut merged: Vec<ManufactCost> = Vec::new();
    for cost in costs.into_iter().filter(|cost| cost.count > 0) {
        // 所有 GOLD 行共用 status.gold，其余成本按 inventory 物品合并。
        let previous =
            merged
                .iter_mut()
                .find(|previous| match (previous.ty.as_str(), cost.ty.as_str()) {
                    ("GOLD", "GOLD") => true,
                    ("GOLD", _) | (_, "GOLD") => false,
                    _ => previous.id == cost.id,
                });
        if let Some(previous) = previous {
            previous.count = previous
                .count
                .checked_add(cost.count)
                .ok_or_else(|| RuleError::internal("制造配方成本溢出"))?;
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
) -> Result<i64, RuleError> {
    accrue_manufacture(state, formulas, slot_id, now)?;
    let harvested = state
        .get_i64(&path(slot_id, "outputSolutionCnt"))
        .unwrap_or(0);
    if harvested <= 0 {
        return Ok(harvested);
    }
    let Some(formula) = formula_for(state, formulas, slot_id)? else {
        return Ok(harvested);
    };
    let mut costs = merged_costs(formula.costs)?;
    let mut prepaid = reservation::read(state, slot_id)?;
    let mut batches = harvested;
    if prepaid.is_none() {
        for cost in &costs {
            let available = if cost.ty == "GOLD" {
                gold_of(state)
            } else {
                state.inventory_count(&cost.id)
            };
            batches = batches.min(available.max(0) / cost.count);
        }
    }
    let count = formula
        .count
        .max(0)
        .checked_mul(batches)
        .ok_or_else(|| RuleError::internal("制造产出数量溢出"))?;
    for cost in &mut costs {
        cost.count = cost.count.checked_mul(batches)
            .ok_or_else(|| RuleError::internal("制造消耗数量溢出"))?;
    }
    let product_input = if prepaid.is_some() {
        0
    } else {
        costs.iter()
            .find(|cost| cost.ty != "GOLD" && cost.id == formula.item_id)
            .map_or(0, |cost| cost.count)
    };
    state
        .inventory_count(&formula.item_id)
        .checked_sub(product_input)
        .and_then(|balance| balance.checked_add(count))
        .ok_or_else(|| RuleError::internal("制造产出库存溢出"))?;
    if batches < harvested {
        // 普通收货继续排产未支付的批次。换方与取消按新计划覆盖剩余份数。
        let remain = state
            .get_i64(&path(slot_id, "remainSolutionCnt"))
            .unwrap_or(0);
        let remain = remain
            .checked_add(harvested - batches)
            .ok_or_else(|| RuleError::internal("制造排产份数溢出"))?;
        set_field(state, slot_id, "remainSolutionCnt", remain)?;
    }
    if batches > 0 {
        if let Some(entry) = prepaid.as_mut() {
            // The output was already paid for when booked. This action only claims it.
            entry.ready = 0;
            reservation::write(state, slot_id, entry)?;
            set_field(state, slot_id, "outputSolutionCnt", 0)?;
        } else {
            // Markerless in-flight plans retain their previous, deferred accounting.
            for cost in &costs {
                if cost.ty == "GOLD" {
                    let balance = gold_of(state) - cost.count;
                    state.wallet_set(dtnext_state::WalletCurrency::Gold, balance)?;
                } else {
                    state.inventory_add(&cost.id, -cost.count)?;
                }
            }
        }
        let speed = 1.0
            + state
                .get(&path(slot_id, "buff"))
                .and_then(|buff| buff.get("speed")?.as_f64())
                .unwrap_or(0.0);
        // 副手报告按旧配方和收货时的有效速度，累计各生产线实际投入的秒数。
        let seconds = (count > 0 && formula.cost_point > 0 && speed > 0.0)
            .then(|| (batches as f64 * formula.cost_point as f64 / speed).round() as i64);
        state.inventory_add(&formula.item_id, count)?;
        out.products.push(ManufacturedProduct {
            batches,
            item_id: formula.item_id,
            count,
            costs,
            seconds,
        });
    } else {
        // 首次收货即使材料不足，已接管的产物库存会记录零余额。
        state.inventory_add(&formula.item_id, 0)?;
    }
    Ok(harvested)
}

/// 结算后重置房间（对应参考实现 settleManufacture 里 settle 之后的收尾逻辑）。
fn reset_room_after_settle(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    supplement: i64,
    harvested: i64,
    input_capacity: i64,
    ts: i64,
) -> Result<bool, RuleError> {
    let remain = state
        .get_i64(&path(slot_id, "remainSolutionCnt"))
        .unwrap_or(0);
    let restocked = harvested > 0
        && supplement > 0
        && remain < input_capacity
        && formula_for(state, formulas, slot_id)?
            .is_some_and(|formula| formula.costs.iter().all(|cost| cost.count <= 0));
    if restocked {
        set_field(state, slot_id, "remainSolutionCnt", input_capacity)?;
        if remain <= 0 {
            // 原计划已耗尽，没有可继承的下一份进度。
            set_process_point(state, slot_id, 0.0)?;
            set_field(state, slot_id, "completeWorkTime", -1)?;
        }
    }
    if restocked || remain > 0 {
        // 有剩余计划时保留已投入下一份的生产进度；只清空本次领取的产出。
        set_field(state, slot_id, "outputSolutionCnt", 0)?;
        set_field(state, slot_id, "lastUpdateTime", ts)?;
        return Ok(restocked);
    }
    set_field(state, slot_id, "state", 0)?;
    state.set_value(&path(slot_id, "formulaId"), serde_json::Value::from(""))?;
    set_field(state, slot_id, "lastUpdateTime", ts)?;
    set_field(state, slot_id, "completeWorkTime", -1)?;
    set_field(state, slot_id, "remainSolutionCnt", 0)?;
    set_field(state, slot_id, "outputSolutionCnt", 0)?;
    set_process_point(state, slot_id, 0.0)?;
    if reservation::exists(state, slot_id) {
        reservation::clear(state, slot_id)?;
    }
    Ok(false)
}


/// 更换制造方案的结果（对应客户端响应的 change 字段，抓包恒 false）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChangeSolutionOutcome {
    /// 房间是否存在：false 时按参考实现直接 return（不改状态、空 delta）。
    pub found: bool,
    /// 目标配方是否可用：false 时按"未解锁"拒绝（不结算已产出、不切换）。
    pub accepted: bool,
    pub settlement: SettleOutcome,
}

/// 切换前推进并结算已产出的批次。PC 在取消排产时发送空配方和零份量；
/// 这个组合停止生产，不应走未知配方的拒绝分支。
pub fn change_manufacture_solution(
    state: &mut PlayerState,
    package: Option<&Package>,
    formulas: &HashMap<String, ManufactFormula>,
    room_slot_id: &str,
    target_formula_id: &str,
    solution_count: i64,
    input_capacity: i64,
    ts: i64,
) -> Result<ChangeSolutionOutcome, RuleError> {
    // Even without a building clock, a rejected change may not publish its
    // attempted harvest, refund, or advancement.
    let mut staged = state.fork();
    let outcome = change_manufacture_plan(
        &mut staged, package, formulas, room_slot_id, target_formula_id, solution_count,
        input_capacity, ts,
    )?;
    if outcome.accepted {
        *state = staged;
    }
    Ok(outcome)
}

fn change_manufacture_plan(
    state: &mut PlayerState,
    package: Option<&Package>,
    formulas: &HashMap<String, ManufactFormula>,
    room_slot_id: &str,
    target_formula_id: &str,
    solution_count: i64,
    input_capacity: i64,
    ts: i64,
) -> Result<ChangeSolutionOutcome, RuleError> {
    let mut out = ChangeSolutionOutcome::default();
    if state.get(&path(room_slot_id, "state")).is_none()
        || state.get_str(&["building", "roomSlots", room_slot_id, "roomId"]).as_deref() != Some("MANUFACTURE")
    {
        return Ok(out);
    }
    out.found = true;
    let cancel = target_formula_id.is_empty() && solution_count == 0;
    let count = solution_count.clamp(0, input_capacity.max(1));
    let same = get_str(state, room_slot_id, "formulaId").as_deref() == Some(target_formula_id);
    let had_prepaid = reservation::exists(state, room_slot_id);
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
        .is_some_and(|formula| formula.costs.iter().any(|cost| cost.count > 0));
    out.settlement.rooms = 1;
    collect_room(state, formulas, room_slot_id, ts, &mut out.settlement)?;
    let old = reservation::read(state, room_slot_id)?;
    let still_legacy = legacy_paid
        && state.get_i64(&path(room_slot_id, "remainSolutionCnt")).unwrap_or(0) > 0;
    let new = match target.as_ref() {
        Some(formula) if !still_legacy && formula.costs.iter().any(|cost| cost.count > 0) => {
            Some(reservation::Reservation::new(formula, count)?)
        }
        _ => None,
    };
    if !reservation::exchange(state, old.as_ref(), new.as_ref())? {
        return Ok(ChangeSolutionOutcome { found: true, ..ChangeSolutionOutcome::default() });
    }
    let keep_progress = same && old.as_ref().is_some_and(|entry| entry.remaining > 0);
    let running = !cancel && !paused_for_staffing(state, room_slot_id);
    set_field(state, room_slot_id, "state", i64::from(running))?;
    state.set_value(
        &path(room_slot_id, "formulaId"),
        serde_json::Value::from(target_formula_id),
    )?;
    set_field(state, room_slot_id, "lastUpdateTime", ts)?;
    set_field(state, room_slot_id, "completeWorkTime", -1)?;
    set_field(state, room_slot_id, "remainSolutionCnt", count)?;
    set_field(state, room_slot_id, "outputSolutionCnt", 0)?;
    if !keep_progress {
        set_process_point(state, room_slot_id, 0.0)?;
    }
    if let Some(entry) = new.as_ref() {
        reservation::write(state, room_slot_id, entry)?;
    } else if old.is_some() {
        reservation::clear(state, room_slot_id)?;
    }
    out.settlement.record(state, package, ts)?;
    out.accepted = true;
    Ok(out)
}

/// `/building/accelerateSolution` 的结果。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AccelerateSolutionOutcome {
    pub applied: bool,
    pub slot_id: String,
    /// 实际消耗的无人机数（cost 缺省时按「立即完成 1 个方案」折算）。
    pub drone_cost: i64,
    /// 本次加速新产出的方案数。
    pub produced: i64,
    /// 加速后剩余的排产份数。
    pub remain: i64,
    /// 加速后的无人机余量。
    pub labor_left: i64,
}

/// 加速制造站当前方案（CS `BuildingManufactLaborAccelRequest`）。
///
/// 对齐 DoctorateTs app/game/modules/building/logic/trading.ts:accelerateSolution（2026-08-25/09-09 口径）：
/// - 房间不存在 / 未开工 / 无配方 / 配方未知 → no-op（202 + 空 delta）；
/// - `cost > 0`：1 架无人机 = `reduce_time_unit` 秒制造时间（官方
///   `building_data.ManufactReduceTimeUnit = 180`，由调用方从内容包读取）→ 先扣无人机，再把进度推进
///   `cost × unit × (1 + buff.speed)`，按 costPoint 折算产出（受 remainSolutionCnt 限制）；
/// - `cost` 缺省/非正：立即完成 1 个方案，无人机消耗
///   `max(1, ceil(costPoint / max(1, unit × (1 + speed))))`；
/// - 无人机不足（`building.status.labor.value < 需要量`）→ no-op，不扣不写；
/// - 偏离：参考实现在加速前会重算房间产能（`_roomCapacity`）；本项目 buff.speed 由 /building/sync
///   的心情/技能投影统一维护，这里直接读已落盘值（与 accrue_manufacture 同源）。
pub fn accelerate_solution(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    cost: Option<i64>,
    reduce_time_unit: i64,
    ts: i64,
) -> Result<AccelerateSolutionOutcome, RuleError> {
    let empty = || AccelerateSolutionOutcome {
        slot_id: slot_id.to_string(),
        ..AccelerateSolutionOutcome::default()
    };
    if state.get(&path(slot_id, "state")).is_none() {
        return Ok(empty());
    }
    if state.get_i64(&path(slot_id, "state")).unwrap_or(0) != 1 {
        return Ok(empty());
    }
    let Some(formula) = formula_for(state, formulas, slot_id)? else {
        return Ok(empty());
    };
    accelerate_solution_with(state, &formula, slot_id, cost, reduce_time_unit, ts)
}

/// 同 accelerate_solution，但配方由调用方给出（分片层已持有配方表副本时避免整表借用冲突）。
pub fn accelerate_solution_with(
    state: &mut PlayerState,
    formula: &ManufactFormula,
    slot_id: &str,
    cost: Option<i64>,
    reduce_time_unit: i64,
    ts: i64,
) -> Result<AccelerateSolutionOutcome, RuleError> {
    let mut out = AccelerateSolutionOutcome {
        slot_id: slot_id.to_string(),
        ..AccelerateSolutionOutcome::default()
    };
    if state.get(&path(slot_id, "state")).is_none() {
        return Ok(out);
    }
    if state.get_i64(&path(slot_id, "state")).unwrap_or(0) != 1
        || paused_for_staffing(state, slot_id)
    {
        return Ok(out);
    }
    if formula.cost_point <= 0 {
        return Ok(out);
    }
    // 原生无人机页按基础工作量计费；干员效率只作用于自然生产。
    let per_drone = reduce_time_unit.max(1) as f64;
    let labor_left = state
        .get_i64(&["building", "status", "labor", "value"])
        .unwrap_or(0);

    // CS 形态：按无人机数推进等价进度。
    if let Some(cost) = cost.filter(|value| *value > 0) {
        if labor_left < cost {
            return Ok(out);
        }
        accrue_manufacture_with(state, formula, slot_id, ts)?;
        let remain = state
            .get_i64(&path(slot_id, "remainSolutionCnt"))
            .unwrap_or(0);
        let available = warehouse_available(state, formula, slot_id, ts);
        let work_limit = remain.min(available.unwrap_or(remain));
        if work_limit <= 0 {
            // 计划已耗尽：不扣无人机、不写状态（参考实现会先扣后判，这里按更安全的口径）。
            return Ok(out);
        }
        let process_point = state
            .get(&path(slot_id, "processPoint"))
            .and_then(|value| value.as_f64())
            .unwrap_or(0.0)
            + (cost as f64) * per_drone;
        let mut produced = (process_point / formula.cost_point as f64).floor() as i64;
        produced = produced.min(work_limit).max(0);
        let process_point = if available.is_some() && produced == work_limit {
            0.0
        } else if produced > 0 {
            process_point - (produced * formula.cost_point) as f64
        } else {
            process_point
        };
        let output = state
            .get_i64(&path(slot_id, "outputSolutionCnt"))
            .unwrap_or(0)
            + produced;
        state.set_i64(&["building", "status", "labor", "value"], labor_left - cost)?;
        set_process_point(state, slot_id, process_point)?;
        if produced > 0 {
            reservation::mark_ready(state, slot_id, produced)?;
            set_field(state, slot_id, "remainSolutionCnt", remain - produced)?;
            set_field(state, slot_id, "outputSolutionCnt", output)?;
        }
        set_field(state, slot_id, "lastUpdateTime", ts)?;
        out.applied = true;
        out.drone_cost = cost;
        out.produced = produced;
        out.remain = remain - produced;
        out.labor_left = labor_left - cost;
        return Ok(out);
    }

    // 兼容旧客户端：立即完成 1 个方案。
    let fallback_cost = ((formula.cost_point as f64) / per_drone).ceil().max(1.0) as i64;
    if labor_left < fallback_cost {
        return Ok(out);
    }
    let remain = state
        .get_i64(&path(slot_id, "remainSolutionCnt"))
        .unwrap_or(0);
    if remain <= 0 || warehouse_available(state, formula, slot_id, ts) == Some(0) {
        return Ok(out);
    }
    let output = state
        .get_i64(&path(slot_id, "outputSolutionCnt"))
        .unwrap_or(0);
    state.set_i64(
        &["building", "status", "labor", "value"],
        labor_left - fallback_cost,
    )?;
    reservation::mark_ready(state, slot_id, 1)?;
    set_field(state, slot_id, "remainSolutionCnt", remain - 1)?;
    set_field(state, slot_id, "outputSolutionCnt", output + 1)?;
    set_process_point(state, slot_id, 0.0)?;
    set_field(state, slot_id, "lastUpdateTime", ts)?;
    set_field(state, slot_id, "completeWorkTime", ts)?;
    out.applied = true;
    out.drone_cost = fallback_cost;
    out.produced = 1;
    out.remain = remain - 1;
    out.labor_left = labor_left - fallback_cost;
    Ok(out)
}
