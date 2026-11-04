//! 制造站结算规则单测（合成配方 + 最小状态，不依赖内容包）。

use std::collections::HashMap;

use dtnext_rules::{
    settle_manufacture, ManufactCost, ManufactFormula, MANUFACT_INPUT_CAPACITY,
};
use dtnext_state::PlayerState;

const TS: i64 = 1_700_000_000;

fn save(output: i64, remain: i64, formula_id: &str, state: i64) -> String {
    format!(
        r#"{{
  "status": {{ "gold": 5000 }},
  "inventory": {{ "3003": 0, "30012": 3, "32001": 10 }},
  "building": {{
    "rooms": {{
      "MANUFACTURE": {{
        "slot_1": {{ "state": {state}, "formulaId": "{formula_id}", "remainSolutionCnt": {remain},
                     "outputSolutionCnt": {output}, "processPoint": 0, "lastUpdateTime": 1000,
                     "completeWorkTime": 1200, "buff": {{ "speed": 0.0 }} }}
      }}
    }}
  }}
}}"#
    )
}

fn free_formula() -> HashMap<String, ManufactFormula> {
    let mut formulas = HashMap::new();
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
    formulas
}

fn paid_formula() -> HashMap<String, ManufactFormula> {
    let mut formulas = free_formula();
    formulas.insert(
        "10".to_string(),
        ManufactFormula {
            formula_id: "10".to_string(),
            item_id: "3263".to_string(),
            count: 1,
            cost_point: 1,
            costs: vec![
                ManufactCost { id: "30012".to_string(), ty: "MATERIAL".to_string(), count: 2 },
                ManufactCost { id: "4001".to_string(), ty: "GOLD".to_string(), count: 1600 },
            ],
        },
    );
    formulas
}

fn one_room() -> Vec<String> {
    vec!["slot_1".to_string()]
}

#[test]
fn free_recipe_settles_all_and_stops_without_supplement() {
    let mut state = PlayerState::from_save_str(&save(73, 0, "4", 1)).unwrap();
    let out = settle_manufacture(&mut state, &free_formula(), &one_room(), 0, TS).unwrap();
    assert_eq!(out.rooms, 1);
    assert_eq!(out.produced_total, 73);
    assert_eq!(out.gained, vec![("3003".to_string(), 73)]);
    assert_eq!(state.inventory_count("3003"), 73);
    let base = ["building", "rooms", "MANUFACTURE", "slot_1"];
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "state"]), Some(0));
    assert_eq!(
        state.get(&[base[0], base[1], base[2], base[3], "formulaId"]).and_then(|v| v.as_str().map(str::to_string)),
        Some(String::new())
    );
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "completeWorkTime"]), Some(-1));
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "remainSolutionCnt"]), Some(0));
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "outputSolutionCnt"]), Some(0));
}

#[test]
fn free_recipe_auto_refills_with_supplement() {
    let mut state = PlayerState::from_save_str(&save(73, 0, "4", 1)).unwrap();
    let out = settle_manufacture(&mut state, &free_formula(), &one_room(), 1, TS).unwrap();
    assert_eq!(out.gained, vec![("3003".to_string(), 73)]);
    assert_eq!(state.inventory_count("3003"), 73);
    let base = ["building", "rooms", "MANUFACTURE", "slot_1"];
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "state"]), Some(1));
    assert_eq!(
        state.get(&[base[0], base[1], base[2], base[3], "formulaId"]).and_then(|v| v.as_str().map(str::to_string)),
        Some("4".to_string())
    );
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "remainSolutionCnt"]), Some(73));
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "outputSolutionCnt"]), Some(0));
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "completeWorkTime"]), Some(-1));
    assert!(state.get_i64(&[base[0], base[1], base[2], base[3], "lastUpdateTime"]) == Some(TS));
}

#[test]
fn free_recipe_refill_is_capped_at_input_capacity() {
    let mut state = PlayerState::from_save_str(&save(99, 0, "4", 1)).unwrap();
    settle_manufacture(&mut state, &free_formula(), &one_room(), 5, TS).unwrap();
    let base = ["building", "rooms", "MANUFACTURE", "slot_1"];
    assert_eq!(
        state.get_i64(&[base[0], base[1], base[2], base[3], "remainSolutionCnt"]),
        Some(MANUFACT_INPUT_CAPACITY)
    );
}

#[test]
fn paid_recipe_partially_settles_when_materials_run_short() {
    // 材料 30012 只有 3，每份要 2 → 只能结算 1 份；金币足够。
    let mut state = PlayerState::from_save_str(&save(5, 0, "10", 1)).unwrap();
    let out = settle_manufacture(&mut state, &paid_formula(), &one_room(), 0, TS).unwrap();
    // 产出 5 份，先入包再回退 4 份 → 净 +1。
    assert_eq!(out.gained, vec![("3263".to_string(), 1)]);
    assert_eq!(state.inventory_count("3263"), 1);
    assert_eq!(state.inventory_count("30012"), 1);
    assert_eq!(out.spent_gold, 1600);
    assert_eq!(state.get_i64(&["status", "gold"]), Some(3400));
    let base = ["building", "rooms", "MANUFACTURE", "slot_1"];
    // 未结算的 4 份退回计划 → remain>0 → 保留配方继续生产。
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "remainSolutionCnt"]), Some(4));
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "state"]), Some(1));
}

#[test]
fn paid_recipe_without_materials_refunds_and_keeps_room() {
    // 材料清空 → 结算失败，产出退回 remain，房间继续运行。
    let mut state = PlayerState::from_save_str(&save(5, 0, "10", 1)).unwrap();
    state.set_i64(&["inventory", "30012"], 0).unwrap();
    let out = settle_manufacture(&mut state, &paid_formula(), &one_room(), 0, TS).unwrap();
    assert!(out.gained.is_empty());
    assert_eq!(out.spent_gold, 0);
    assert_eq!(state.inventory_count("3263"), 0);
    let base = ["building", "rooms", "MANUFACTURE", "slot_1"];
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "remainSolutionCnt"]), Some(5));
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], "outputSolutionCnt"]), Some(0));
}

#[test]
fn unknown_slot_is_skipped() {
    let mut state = PlayerState::from_save_str(&save(0, 0, "4", 1)).unwrap();
    let out = settle_manufacture(
        &mut state,
        &free_formula(),
        &["nope".to_string()],
        1,
        TS,
    )
    .unwrap();
    assert_eq!(out.rooms, 1);
    assert_eq!(out.produced_total, 0);
    assert!(out.gained.is_empty());
}

#[test]
fn settle_accrues_before_settling() {
    // 存档 lastUpdateTime=1000；TS 时制造站应先把时间推进产物再结算。
    let mut state = PlayerState::from_save_str(&save(0, 73, "4", 1)).unwrap();
    let out = settle_manufacture(&mut state, &free_formula(), &one_room(), 0, TS).unwrap();
    assert_eq!(out.produced_total, 73, "结算前应先累计生产");
    assert_eq!(state.inventory_count("3003"), 73);
}
