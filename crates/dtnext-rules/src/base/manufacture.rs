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
#[derive(Debug, Clone, PartialEq, Eq)]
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
pub fn accrue_manufacture(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    ts: i64,
) -> Result<ManufactureAccrual, RuleError> {
    if state.get_i64(&path(slot_id, "state")).unwrap_or(0) != 1 {
        return Ok(ManufactureAccrual::default());
    }
    let Some(formula) = formula_for(state, formulas, slot_id) else {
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

/// 一次结算的结果（响应 supplement 字段 = 请求里的房间数）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SettleOutcome {
    /// 结算的房间数（= room_slot_ids.len()，对齐参考实现的 supplement 字段）。
    pub rooms: usize,
    /// 本次实际承担成本并结算的方案数总和（任务/勋章事件口径）。
    pub produced_total: i64,
    /// 实际发放的物品（itemId, count），供测试/日志核对。
    pub gained: Vec<(String, i64)>,
    /// 副手报告日聚合：本次实际入包的主产物 (itemId, 总数量, 生产秒)。
    ///
    /// 生产秒 = 已结算方案数 × 配方 CostPoint ÷ 有效速度（1 + room.buff.speed），
    /// 即「多条生产线累计生产秒」；官服 2026-11-12 抓包 3003 赤金 18 份 × 4320 =
    /// 77760 与本口径精确一致。同一次结算的主产物可能来自多个房间，逐房间推入。
    pub assist: Vec<(String, i64, i64)>,
    /// 消耗的金币（GOLD 成本）。
    pub spent_gold: i64,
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
fn formula_for(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
) -> Option<ManufactFormula> {
    let formula_id = get_str(state, slot_id, "formulaId")?;
    if formula_id.is_empty() {
        return None;
    }
    formulas.get(&formula_id).cloned()
}

/// 制造站结算：把 outputSolutionCnt 换成物品入包、扣材料/金币，然后重置房间状态。
///
/// 对齐 DoctorateTs settleManufacture + _settleManufactureInternal：
/// - 先 accrue_manufacture 把到 ts 为止的产出累计进来；
/// - 产出：formula.itemId × count × outputSolutionCnt 直写 inventory；
/// - 消耗：costs（GOLD 扣 status.gold，其余扣 inventory），材料不足按可承担份数部分结算；
/// - 结算后：remainSolutionCnt>0 → 保留配方与本次累计后的部分进度（只清空 output，lastUpdateTime=ts）；
///   计划耗尽且是免费配方且 supplement>0 → 自动补货（remain=min(内容包上限, max(remain, 本轮收获数))）；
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
        accrue_manufacture(state, formulas, slot_id, ts)?;
        let harvested = state
            .get_i64(&path(slot_id, "outputSolutionCnt"))
            .unwrap_or(0);
        out.produced_total += settle_room_internal(state, formulas, slot_id, harvested, &mut out)?;
        reset_room_after_settle(
            state,
            formulas,
            slot_id,
            supplement,
            harvested,
            input_capacity.max(1),
            ts,
        )?;
    }
    if let Some(package) = package {
        crate::mission::mission_only::record_gold(state, package, ts, out.spent_gold)?;
    }
    // 勋章 BuildingManufactureProductTimes：累计制造产出的方案数（实时/重放共用本函数）。
    if out.produced_total > 0 {
        crate::medal_progress::record_manufacture(state, out.produced_total);
    }
    Ok(out)
}

/// 结算一个房间的产出/消耗（对应参考实现的 _settleManufactureInternal）。
fn settle_room_internal(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    harvested: i64,
    out: &mut SettleOutcome,
) -> Result<i64, RuleError> {
    if harvested <= 0 {
        return Ok(0);
    }
    let Some(formula) = formula_for(state, formulas, slot_id) else {
        return Ok(0);
    };
    let per_count = formula.count.max(0);
    // 副手报告的生产秒口径：按房间当前有效速度（100% + buff.speed）折算。
    let speed_bonus = state
        .get(&path(slot_id, "buff"))
        .and_then(|buff| buff.get("speed").and_then(|value| value.as_f64()))
        .unwrap_or(0.0);
    let speed = 1.0 + speed_bonus;
    let gain_count = per_count.saturating_mul(harvested);
    let item_id = formula.item_id.clone();
    let costs = formula.costs.clone();
    state.inventory_add(&item_id, gain_count)?;

    // 余额校验：只结算能承担的部分，避免负库存/负金币。
    let mut affordable = harvested;
    for cost in &costs {
        if cost.count <= 0 {
            continue;
        }
        let need = cost.count.saturating_mul(harvested);
        let have = if cost.ty == "GOLD" {
            gold_of(state)
        } else {
            state.inventory_count(&cost.id)
        };
        if need > 0 && have < need {
            affordable = affordable.min(have / cost.count);
        }
    }
    if affordable <= 0 {
        // 材料不足：回退产出，已产方案退回 remainSolutionCnt，等下次结算再补扣。
        state.inventory_add(&item_id, -gain_count)?;
        let remain = state
            .get_i64(&path(slot_id, "remainSolutionCnt"))
            .unwrap_or(0);
        set_field(state, slot_id, "remainSolutionCnt", remain + harvested)?;
        set_field(state, slot_id, "outputSolutionCnt", 0)?;
        return Ok(0);
    }
    let settle_count = harvested.min(affordable);
    if settle_count != harvested {
        let unsold = harvested - settle_count;
        state.inventory_add(&item_id, -per_count.saturating_mul(unsold))?;
        let remain = state
            .get_i64(&path(slot_id, "remainSolutionCnt"))
            .unwrap_or(0);
        set_field(state, slot_id, "remainSolutionCnt", remain + unsold)?;
        set_field(state, slot_id, "outputSolutionCnt", unsold)?;
    }
    for cost in &costs {
        if cost.count <= 0 {
            continue;
        }
        let amount = cost.count.saturating_mul(settle_count);
        if cost.ty == "GOLD" {
            let gold = gold_of(state);
            state.set_i64(&["status", "gold"], gold - amount)?;
            out.spent_gold = out.spent_gold.saturating_add(amount);
        } else {
            state.inventory_add(&cost.id, -amount)?;
        }
    }
    if gain_count > 0 {
        // 先推副手报告明细（item_id 随后被 gained 移动）。
        if formula.cost_point > 0 && speed > 0.0 {
            let seconds =
                ((settle_count as f64) * (formula.cost_point as f64) / speed).round() as i64;
            out.assist.push((
                item_id.clone(),
                per_count.saturating_mul(settle_count),
                seconds,
            ));
        }
        out.gained
            .push((item_id, per_count.saturating_mul(settle_count)));
    }
    Ok(settle_count)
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
) -> Result<(), RuleError> {
    let remain = state
        .get_i64(&path(slot_id, "remainSolutionCnt"))
        .unwrap_or(0);
    if remain > 0 {
        // 计划未耗尽：只清已收获的产出；accrue 已推进到 ts，下一份的部分进度必须保留。
        set_field(state, slot_id, "outputSolutionCnt", 0)?;
        set_field(state, slot_id, "lastUpdateTime", ts)?;
        return Ok(());
    }
    let formula = formula_for(state, formulas, slot_id);
    let is_free = formula
        .as_ref()
        .map(|f| f.costs.iter().all(|cost| cost.count <= 0))
        .unwrap_or(false);
    if is_free && supplement > 0 {
        // 免费配方（F_GOLD/F_EXP 等）自动补货：把本轮收获数回填为剩余计划。
        // 参考实现此处读的是结算后的 outputSolutionCnt（此时已被清零），实际不会补货；
        // 这里按文档意图用"本轮收获数"回填，让客户端每次收获都带 supplement 时保持连续生产。
        let backfill = remain.max(harvested).min(input_capacity.max(1));
        set_field(state, slot_id, "remainSolutionCnt", backfill)?;
        set_field(state, slot_id, "outputSolutionCnt", 0)?;
        set_process_point(state, slot_id, 0.0)?;
        set_field(state, slot_id, "lastUpdateTime", ts)?;
        set_field(state, slot_id, "completeWorkTime", -1)?;
        return Ok(());
    }
    // 计划耗尽且不补货：停止并清空房间。
    set_field(state, slot_id, "state", 0)?;
    state.set_value(&path(slot_id, "formulaId"), serde_json::Value::from(""))?;
    set_field(state, slot_id, "lastUpdateTime", ts)?;
    set_field(state, slot_id, "completeWorkTime", -1)?;
    set_field(state, slot_id, "remainSolutionCnt", 0)?;
    set_field(state, slot_id, "outputSolutionCnt", 0)?;
    set_process_point(state, slot_id, 0.0)?;
    Ok(())
}

/// 更换制造方案的结果（对应客户端响应的 change 字段，抓包恒 false）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChangeSolutionOutcome {
    /// 房间是否存在：false 时按参考实现直接 return（不改状态、空 delta）。
    pub found: bool,
    /// 目标配方是否可用：false 时按"未解锁"拒绝（不结算已产出、不切换）。
    pub accepted: bool,
    /// 切换前结算掉的方案数（供测试/日志核对）。
    pub settled: i64,
}

/// 切换前推进并结算已产出的批次。PC 在取消排产时发送空配方和零份量；
/// 这个组合停止生产，不应走未知配方的拒绝分支。
pub fn change_manufacture_solution(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    room_slot_id: &str,
    target_formula_id: &str,
    solution_count: i64,
    input_capacity: i64,
    ts: i64,
) -> Result<ChangeSolutionOutcome, RuleError> {
    let mut out = ChangeSolutionOutcome::default();
    if state.get(&path(room_slot_id, "state")).is_none() {
        return Ok(out);
    }
    out.found = true;
    let cancel = target_formula_id.is_empty() && solution_count == 0;
    if !cancel {
        let Some(target) = formulas.get(target_formula_id) else {
            return Ok(out);
        };
        if !crate::formula_unlock::requirements_satisfied(
            state,
            &target.require_rooms,
            &target.require_stages,
        ) {
            return Ok(out);
        }
    }
    // 先推进并结算当前方案：与参考实现 _accrueManufacture + _settleManufactureInternal 一致。
    accrue_manufacture(state, formulas, room_slot_id, ts)?;
    let harvested = state
        .get_i64(&path(room_slot_id, "outputSolutionCnt"))
        .unwrap_or(0);
    out.settled = harvested;
    let mut settled = SettleOutcome::default();
    settle_room_internal(state, formulas, room_slot_id, harvested, &mut settled)?;
    set_field(state, room_slot_id, "state", i64::from(!cancel))?;
    state.set_value(
        &path(room_slot_id, "formulaId"),
        serde_json::Value::from(target_formula_id),
    )?;
    set_field(state, room_slot_id, "lastUpdateTime", ts)?;
    set_field(state, room_slot_id, "completeWorkTime", -1)?;
    let count = solution_count.max(0).min(input_capacity.max(1));
    set_field(state, room_slot_id, "remainSolutionCnt", count)?;
    set_field(state, room_slot_id, "outputSolutionCnt", 0)?;
    set_process_point(state, room_slot_id, 0.0)?;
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
    let Some(formula) = formula_for(state, formulas, slot_id) else {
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
    if state.get_i64(&path(slot_id, "state")).unwrap_or(0) != 1 {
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
