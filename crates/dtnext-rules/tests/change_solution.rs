//! /building/changeManufactureSolution 规则单测（合成配方 + 最小状态，不依赖内容包）。

use std::collections::HashMap;

use dtnext_rules::{
    change_manufacture_solution, ManufactCost, ManufactFormula, MANUFACT_INPUT_CAPACITY,
};
use dtnext_state::PlayerState;

const TS: i64 = 1_700_000_000;
const BASE: [&str; 4] = ["building", "rooms", "MANUFACTURE", "slot_1"];

fn save(state: i64, output: i64, remain: i64, formula_id: &str, last_update: i64) -> String {
    format!(
        r#"{{
  "status": {{ "gold": 5000 }},
  "inventory": {{ "3003": 0, "2002": 0 }},
  "building": {{
    "rooms": {{
      "MANUFACTURE": {{
        "slot_1": {{ "state": {state}, "formulaId": "{formula_id}", "remainSolutionCnt": {remain},
                     "outputSolutionCnt": {output}, "processPoint": 1000, "lastUpdateTime": {last_update},
                     "completeWorkTime": 1200, "buff": {{ "speed": 0.0 }} }}
      }}
    }}
  }}
}}"#
    )
}

fn formulas() -> HashMap<String, ManufactFormula> {
    let mut formulas = HashMap::new();
    // 当前方案：4 号 → 3003，4320 点/份，免费。
    formulas.insert(
        "4".to_string(),
        ManufactFormula {
            formula_id: "4".to_string(),
            item_id: "3003".to_string(),
            count: 1,
            cost_point: 4320,
            costs: Vec::new(),
        },
    );
    // 目标方案：2 号 → 2002，4800 点/份，免费。
    formulas.insert(
        "2".to_string(),
        ManufactFormula {
            formula_id: "2".to_string(),
            item_id: "2002".to_string(),
            count: 1,
            cost_point: 4800,
            costs: Vec::new(),
        },
    );
    // 付费配方：10 号 → 3263，每份要 3003 × 2。
    formulas.insert(
        "10".to_string(),
        ManufactFormula {
            formula_id: "10".to_string(),
            item_id: "3263".to_string(),
            count: 1,
            cost_point: 1,
            costs: vec![ManufactCost {
                id: "3003".to_string(),
                ty: "MATERIAL".to_string(),
                count: 2,
            }],
        },
    );
    formulas
}

fn field(state: &mut PlayerState, key: &str) -> Option<serde_json::Value> {
    state.get(&[BASE[0], BASE[1], BASE[2], BASE[3], key])
}

#[test]
fn switch_settles_output_then_resets_progress() {
    let mut state = PlayerState::from_save_str(&save(1, 3, 5, "4", 1000)).unwrap();
    // elapsed = TS-1000 秒 × 速度 1 ⇒ 大量生产点，但 remain 只有 5，先产出到上限。
    let out = change_manufacture_solution(&mut state, &formulas(), "slot_1", "2", 40, TS).unwrap();
    assert!(out.found && out.accepted);
    // 存档里已有 3 份，本轮再产出 remain=5 份（累计到 outputSolutionCnt）→ 8 份结算。
    assert_eq!(out.settled, 8);
    assert_eq!(state.inventory_count("3003"), 8);
    assert_eq!(field(&mut state, "state").and_then(|v| v.as_i64()), Some(1));
    assert_eq!(
        field(&mut state, "formulaId").and_then(|v| v.as_str().map(str::to_string)),
        Some("2".to_string())
    );
    assert_eq!(field(&mut state, "remainSolutionCnt").and_then(|v| v.as_i64()), Some(40));
    assert_eq!(field(&mut state, "outputSolutionCnt").and_then(|v| v.as_i64()), Some(0));
    assert_eq!(field(&mut state, "processPoint").and_then(|v| v.as_f64()), Some(0.0));
    assert_eq!(field(&mut state, "completeWorkTime").and_then(|v| v.as_i64()), Some(-1));
    assert_eq!(field(&mut state, "lastUpdateTime").and_then(|v| v.as_i64()), Some(TS));
}

#[test]
fn unknown_room_is_noop() {
    let mut state = PlayerState::from_save_str(&save(1, 3, 5, "4", 1000)).unwrap();
    let out = change_manufacture_solution(&mut state, &formulas(), "slot_99", "2", 40, TS).unwrap();
    assert!(!out.found && !out.accepted && out.settled == 0);
    assert_eq!(state.inventory_count("3003"), 0);
    assert!(field(&mut state, "formulaId").is_some());
    assert_eq!(field(&mut state, "lastUpdateTime").and_then(|v| v.as_i64()), Some(1000));
}

#[test]
fn unknown_formula_does_not_settle_or_switch() {
    let mut state = PlayerState::from_save_str(&save(1, 3, 5, "4", 1000)).unwrap();
    let out = change_manufacture_solution(&mut state, &formulas(), "slot_1", "9", 40, TS).unwrap();
    assert!(out.found);
    assert!(!out.accepted);
    assert_eq!(out.settled, 0);
    // 未结算：产出没有变成物品，房间还是旧配方/旧进度。
    assert_eq!(state.inventory_count("3003"), 0);
    assert_eq!(
        field(&mut state, "formulaId").and_then(|v| v.as_str().map(str::to_string)),
        Some("4".to_string())
    );
    assert_eq!(field(&mut state, "outputSolutionCnt").and_then(|v| v.as_i64()), Some(3));
    assert_eq!(field(&mut state, "lastUpdateTime").and_then(|v| v.as_i64()), Some(1000));
}

#[test]
fn solution_count_is_clamped_to_capacity() {
    let mut state = PlayerState::from_save_str(&save(1, 0, 0, "4", TS)).unwrap();
    let out = change_manufacture_solution(&mut state, &formulas(), "slot_1", "2", 1_000, TS).unwrap();
    assert!(out.accepted);
    assert_eq!(
        field(&mut state, "remainSolutionCnt").and_then(|v| v.as_i64()),
        Some(MANUFACT_INPUT_CAPACITY)
    );

    let out = change_manufacture_solution(&mut state, &formulas(), "slot_1", "2", -5, TS).unwrap();
    assert!(out.accepted);
    assert_eq!(field(&mut state, "remainSolutionCnt").and_then(|v| v.as_i64()), Some(0));
}

#[test]
fn stopped_room_switches_without_accrual() {
    // state=0（停机）→ 不累计也不结算，只切配方并重新开产。
    let mut state = PlayerState::from_save_str(&save(0, 7, 3, "4", 1000)).unwrap();
    let out = change_manufacture_solution(&mut state, &formulas(), "slot_1", "2", 12, TS).unwrap();
    assert!(out.accepted);
    assert_eq!(out.settled, 7);
    // accrue_manufacture 对停机房间直接返回，outputSolutionCnt 仍是存档里的 7，照常结算。
    assert_eq!(state.inventory_count("3003"), 7);
    assert_eq!(field(&mut state, "state").and_then(|v| v.as_i64()), Some(1));
    assert_eq!(field(&mut state, "remainSolutionCnt").and_then(|v| v.as_i64()), Some(12));
}

#[test]
fn paid_formula_settlement_spends_inventory() {
    let mut state = PlayerState::from_save_str(&save(1, 2, 9, "10", TS)).unwrap();
    // 10 号配方一份要 3003 × 2：结算 2 份消耗 4 个 3003，玩家没有库存 → 只能结算 0 份。
    let out = change_manufacture_solution(&mut state, &formulas(), "slot_1", "2", 5, TS).unwrap();
    assert!(out.accepted);
    assert_eq!(out.settled, 2);
    // 材料不足：产出回退到 remainSolutionCnt，物品不发放。
    assert_eq!(state.inventory_count("3003"), 0);
    assert_eq!(state.inventory_count("3263"), 0);
}
