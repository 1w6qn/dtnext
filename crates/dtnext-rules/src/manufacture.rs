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
    pub costs: Vec<ManufactCost>,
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
        costs,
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
    let Some(formula_id) = get_str(state, slot_id, "formulaId") else {
        return Ok(ManufactureAccrual::default());
    };
    let Some(formula) = formulas.get(&formula_id) else {
        return Ok(ManufactureAccrual::default());
    };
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

    let process_point = state
        .get(&path(slot_id, "processPoint"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let mut process_point = process_point + (elapsed as f64) * speed;
    let produced_raw = (process_point / formula.cost_point as f64).floor() as i64;
    let produced = produced_raw.min(remain);
    if produced > 0 {
        process_point -= (produced * formula.cost_point) as f64;
    }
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
