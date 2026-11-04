//! 加工站合成（`/building/workshopSynthesis`）：配方表/解锁、成本修正、消耗与钳制。
//!
//! 真实存档 `D:/develop/DoctorateTs/data/user/databases/1.json` 的 `slot_32` 是空加工站
//! （L3，`charInstIds: [-1]`），`inventory.3112 = 1948`；内容包缺失时跳过。
use dtnext_data::Package;
use dtnext_rules::{
    active_buffs, apply_workshop_synthesis, effective_ap_cost, effective_ap_cost_with,
    effective_gold_cost,
    extra_outcome_multiplier,
    forced_drop_from_buffs, forced_drop_item, formula_unlocked, load_char_names, load_item_catalog,
    load_workshop_bonus, load_workshop_formulas, plan_workshop_synthesis, workshop_prob_context,
    workshop_synthesis, WorkshopProbContext, WorkshopRng,
    SynthesisOutcome, WorkshopFormula,
};
use dtnext_state::PlayerState;
use serde_json::json;

const REAL_SAVE: &str = "D:/develop/DoctorateTs/data/user/databases/1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const CARBON: &str = "3112";
const CARBON_BRICK: &str = "3131";

fn open_pkg() -> Option<Package> {
    Package::open(&format!("../../data/pkg/{PKG_HASH}")).ok()
}

fn real_state() -> Option<PlayerState> {
    let raw = std::fs::read_to_string(REAL_SAVE).ok()?;
    Some(PlayerState::from_save_str(&raw).expect("import real save"))
}

fn gold(state: &mut PlayerState) -> i64 {
    state.get_i64(&["status", "gold"]).unwrap_or(0)
}

fn ap_of(state: &mut PlayerState, inst: &str) -> i64 {
    state
        .get_i64(&["building", "chars", inst, "ap"])
        .unwrap_or(0)
}

fn formulas() -> Option<(Package, std::collections::HashMap<String, WorkshopFormula>)> {
    let package = open_pkg()?;
    let formulas = load_workshop_formulas(&package);
    Some((package, formulas))
}

/// 固定序列随机源：测试里用 0.99 关掉概率判定、用 0.0 强制命中。
struct FixedRng {
    values: Vec<f64>,
    cursor: usize,
}

impl FixedRng {
    fn new(values: &[f64]) -> Self {
        Self {
            values: values.to_vec(),
            cursor: 0,
        }
    }
}

impl WorkshopRng for FixedRng {
    fn next_f64(&mut self) -> f64 {
        if self.values.is_empty() {
            return 0.99;
        }
        let value = self.values[self.cursor % self.values.len()];
        self.cursor += 1;
        value
    }
}

/// 用给定随机序列跑一次合成（返回结算结果）。
fn synth_with_rolls(
    state: &mut PlayerState,
    package: &Package,
    formulas: &std::collections::HashMap<String, WorkshopFormula>,
    formula_id: &str,
    times: i64,
    rolls: &[f64],
) -> SynthesisOutcome {
    let bonus = load_workshop_bonus(package);
    let items = load_item_catalog(package);
    let names = load_char_names(package);
    let mut rng = FixedRng::new(rolls);
    match plan_workshop_synthesis(
        state,
        formulas,
        &bonus,
        &items,
        &names,
        package,
        formula_id,
        times,
        &mut rng,
    )
        .expect("plan")
    {
        Some(plan) => apply_workshop_synthesis(state, &plan).expect("apply"),
        None => SynthesisOutcome::default(),
    }
}

/// 派驻一名干员到加工站（不存在的实例用 999 造一个）。
fn station(state: &mut PlayerState, inst: i64, char_id: &str) {
    let key = inst.to_string();
    state
        .set_value(
            &["building", "roomSlots", "slot_32", "charInstIds"],
            json!([inst]),
        )
        .expect("station");
    state
        .set_value(&["troop", "chars", &key, "charId"], json!(char_id))
        .expect("char id");
    state
        .set_i64(&["troop", "chars", &key, "level"], 90)
        .expect("level");
    state
        .set_i64(&["troop", "chars", &key, "evolvePhase"], 2)
        .expect("phase");
    state
        .set_i64(&["building", "chars", &key, "ap"], 8_640_000)
        .expect("ap");
}

#[test]
fn real_formulas_load_and_unlock_against_the_save() {
    let Some((_package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: save not found");
        return;
    };
    assert_eq!(formulas.len(), 68, "内容包应含 68 条加工配方");
    let f1 = formulas.get("1").expect("formula 1");
    assert_eq!(f1.item_id, "3131");
    assert_eq!(f1.count, 1);
    assert_eq!(f1.gold_cost, 800);
    assert_eq!(f1.ap_cost, 360_000);
    assert_eq!(f1.buff_type, "W_BUILDING");
    assert_eq!(f1.costs.len(), 1);
    assert_eq!(f1.costs[0].id, CARBON);
    assert_eq!(f1.costs[0].count, 2);
    assert_eq!(f1.require_rooms.len(), 1);
    assert_eq!(f1.require_rooms[0].room_flag, 1024);
    assert_eq!(f1.require_rooms[0].room_level, 1);
    assert!(f1.require_stages.is_empty());
    let f12 = formulas.get("12").expect("formula 12");
    assert_eq!(f12.buff_type, "W_EVOLVE");
    assert_eq!(f12.ap_cost, 2_880_000);
    assert_eq!(f12.require_rooms[0].room_level, 3);
    // 满配存档：只有 6 条需要未通关主线的配方未解锁。
    let mut locked: Vec<&str> = formulas
        .values()
        .filter(|formula| !formula_unlocked(&mut state, formula))
        .map(|formula| formula.formula_id.as_str())
        .collect();
    locked.sort_unstable();
    assert_eq!(locked, ["63", "64", "65", "66", "67", "68"]);
    assert!(formula_unlocked(&mut state, f1));
}

#[test]
fn cost_modifiers_follow_the_real_skill_descriptions() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let f1 = formulas.get("1").expect("formula 1");
    let f12 = formulas.get("12").expect("formula 12");
    // 无成本类技能：按配方基础值。
    let kalts = active_buffs(&package, "char_003_kalts", 90, 0, "WORKSHOP", false);
    assert_eq!(effective_ap_cost(&kalts, f1), 360_000);
    assert_eq!(effective_gold_cost(&kalts, f1), 800);
    // mudrok：「心情消耗恒定为 2」→ 8 点配方覆盖成 2 点。
    let mudrok = active_buffs(&package, "char_311_mudrok", 90, 0, "WORKSHOP", false);
    assert_eq!(effective_ap_cost(&mudrok, f12), 720_000);
    assert_eq!(effective_ap_cost(&mudrok, f1), 360_000, "恒定为 2 点对 1 点配方不生效（绝对值覆盖仍为 2 点，但此处 F_EVOLVE 不匹配 W_BUILDING）");
    // mgllan：「4 以上 -2」→ 8 点回到 6 点。
    let mgllan = active_buffs(&package, "char_248_mgllan", 90, 2, "WORKSHOP", false);
    assert_eq!(effective_ap_cost(&mgllan, f12), 2_160_000);
    // lolxh：「4 以上除以 4」→ 8 点回到 2 点。
    let lolxh = active_buffs(&package, "char_4067_lolxh", 90, 1, "WORKSHOP", false);
    assert_eq!(effective_ap_cost(&lolxh, f12), 720_000);
    // blemsh：「减免龙门币消耗」（F_EVOLVE）→ 手续费 0，但 W_BUILDING 不变。
    let blemsh = active_buffs(&package, "char_423_blemsh", 90, 0, "WORKSHOP", false);
    assert_eq!(effective_gold_cost(&blemsh, f12), 0);
    assert_eq!(effective_gold_cost(&blemsh, f1), 800);
    // crow 只作用于技巧概要（F_SKILL）→ 精英/建筑配方不变。
    let crow = active_buffs(&package, "char_421_crow", 90, 0, "WORKSHOP", false);
    assert_eq!(effective_ap_cost(&crow, f12), 2_880_000);
    // 未建模的条件式描述（nian「相应配方全部 +2」）保持基础值。
    let nian = active_buffs(&package, "char_2014_nian", 90, 0, "WORKSHOP", false);
    assert_eq!(effective_ap_cost(&nian, f12), 2_880_000);
}

#[test]
fn synthesis_consumes_materials_gold_and_mood() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: save not found");
        return;
    };
    state.set_i64(&["inventory", CARBON], 10).expect("carbon");
    state.set_i64(&["inventory", CARBON_BRICK], 0).expect("brick");
    state
        .set_value(&["building", "roomSlots", "slot_32", "charInstIds"], json!([224]))
        .expect("station kalts");
    state.set_i64(&["building", "chars", "224", "ap"], 8_640_000).expect("ap");
    let before_gold = gold(&mut state);
    let outcome = synth_with_rolls(&mut state, &package, &formulas, "1", 3, &[0.99]);
    assert_eq!(outcome.applied, 3);
    assert_eq!(outcome.item_id.as_deref(), Some(CARBON_BRICK));
    assert_eq!(outcome.ap_cost_per, 360_000);
    assert_eq!(outcome.gold_cost_per, 800);
    assert_eq!(state.inventory_count(CARBON), 4, "每次 2 个碳，3 次消耗 6");
    assert_eq!(state.inventory_count(CARBON_BRICK), 3, "主产物按次数计入");
    assert_eq!(gold(&mut state), before_gold - 2_400);
    assert_eq!(ap_of(&mut state, "224"), 8_640_000 - 3 * 360_000);
}

#[test]
fn affordability_clamps_to_materials_and_mood() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: save not found");
        return;
    };
    // 材料只够 2 次（5 / 2）。
    state.set_i64(&["inventory", CARBON], 5).expect("carbon");
    state
        .set_value(&["building", "roomSlots", "slot_32", "charInstIds"], json!([224]))
        .expect("station");
    state.set_i64(&["building", "chars", "224", "ap"], 8_640_000).expect("ap");
    let outcome = synth_with_rolls(&mut state, &package, &formulas, "1", 9, &[0.99]);
    assert_eq!(outcome.applied, 2);
    assert_eq!(state.inventory_count(CARBON), 1);
    assert_eq!(state.inventory_count(CARBON_BRICK), 2);
    // 心情只够 1 次（500000 / 360000）。
    let Some(mut state) = real_state() else { return };
    state.set_i64(&["inventory", CARBON], 100).expect("carbon");
    state
        .set_value(&["building", "roomSlots", "slot_32", "charInstIds"], json!([224]))
        .expect("station");
    state.set_i64(&["building", "chars", "224", "ap"], 500_000).expect("ap");
    let bricks = state.inventory_count(CARBON_BRICK);
    let outcome = synth_with_rolls(&mut state, &package, &formulas, "1", 5, &[0.99]);
    assert_eq!(outcome.applied, 1);
    assert_eq!(state.inventory_count(CARBON), 98);
    assert_eq!(state.inventory_count(CARBON_BRICK), bricks + 1);
    assert_eq!(ap_of(&mut state, "224"), 140_000);
}

#[test]
fn invalid_formula_times_or_materials_are_noop() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: save not found");
        return;
    };
    state.set_i64(&["inventory", CARBON], 10).expect("carbon");
    let before_gold = gold(&mut state);
    let before_bricks = state.inventory_count(CARBON_BRICK);
    for (formula, times) in [("1", 0i64), ("1", -3), ("999", 1), ("68", 1)] {
        let outcome = workshop_synthesis(&mut state, &formulas, &package, formula, times)
            .expect("synthesis");
        assert_eq!(outcome.applied, 0, "formula {formula} times {times} 应为 no-op");
        assert_eq!(outcome.item_id, None);
    }
    assert_eq!(state.inventory_count(CARBON), 10, "no-op 不扣材料");
    assert_eq!(state.inventory_count(CARBON_BRICK), before_bricks);
    assert_eq!(gold(&mut state), before_gold);
}

#[test]
fn without_a_stationed_char_the_base_cost_applies_but_no_mood_is_spent() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: save not found");
        return;
    };
    state.set_i64(&["inventory", CARBON], 10).expect("carbon");
    let ap_before = ap_of(&mut state, "224");
    let outcome = workshop_synthesis(&mut state, &formulas, &package, "1", 2).expect("synthesis");
    assert_eq!(outcome.applied, 2);
    assert_eq!(outcome.ap_cost_per, 360_000);
    assert_eq!(state.inventory_count(CARBON), 6);
    assert_eq!(ap_of(&mut state, "224"), ap_before, "无进驻干员不扣心情");
}

#[test]
fn bonus_outcome_hits_on_a_low_roll() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: save not found");
        return;
    };
    state.set_i64(&["inventory", CARBON], 100).expect("carbon");
    state.set_i64(&["inventory", CARBON_BRICK], 0).expect("brick");
    station(&mut state, 224, "char_003_kalts");
    // 公式 1：基础概率 0.1、副产物只有 3112 一件；roll 0.0 必中。
    let outcome = synth_with_rolls(&mut state, &package, &formulas, "1", 2, &[0.0]);
    assert_eq!(outcome.applied, 2);
    assert_eq!(state.inventory_count(CARBON), 100 - 4 + 2, "两次都命中副产物 3112");
    assert_eq!(state.inventory_count(CARBON_BRICK), 2);
}

#[test]
fn ws_bonus_charge_makes_the_next_craft_guaranteed() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    // 真实内容包里只有 char_4019_ncdeer 带 ws_bonus1_40 / ws_bonus2_80。
    let Some(mut state) = real_state() else {
        eprintln!("skip: save not found");
        return;
    };
    state.set_i64(&["inventory", CARBON], 100).expect("carbon");
    state.set_i64(&["inventory", CARBON_BRICK], 0).expect("brick");
    station(&mut state, 999, "char_4019_ncdeer");
    state
        .set_value(
            &["building", "status", "workshop", "bonus", "ws_bonus1_40"],
            json!([39, 40]),
        )
        .expect("bonus state");
    state
        .set_i64(&["building", "status", "workshop", "bonusActive"], 0)
        .expect("bonus active");
    // 第一次：蓄力满格（39 → 40），本次不产副产物，但把 bonusActive 打开。
    synth_with_rolls(&mut state, &package, &formulas, "1", 1, &[0.99]);
    assert_eq!(
        state.get(&["building", "status", "workshop", "bonus", "ws_bonus1_40"]),
        Some(json!([40, 40]))
    );
    assert_eq!(
        state.get_i64(&["building", "status", "workshop", "bonusActive"]),
        Some(1)
    );
    // 第二次：charged ⇒ 即使 roll 落在概率外也必出副产物，并把首个蓄力位清零。
    let before = state.inventory_count(CARBON);
    synth_with_rolls(&mut state, &package, &formulas, "1", 1, &[0.99]);
    assert_eq!(
        state.get(&["building", "status", "workshop", "bonus", "ws_bonus1_40"]),
        Some(json!([0, 40]))
    );
    assert_eq!(
        state.get_i64(&["building", "status", "workshop", "bonusActive"]),
        Some(0)
    );
    assert_eq!(
        state.inventory_count(CARBON),
        before - 2 + 1,
        "必出副产物 3112"
    );
}

#[test]
fn no_bonus_counter_triggers_mood_recovery() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    // char_293_thorns：每 2 次没有副产物 → 恢复自身一次配方心情。
    let Some(mut state) = real_state() else {
        eprintln!("skip: save not found");
        return;
    };
    state.set_i64(&["inventory", CARBON], 100).expect("carbon");
    station(&mut state, 167, "char_293_thorns");
    state
        .set_i64(
            &["building", "rooms", "WORKSHOP", "slot_32", "statistic", "noAddition"],
            0,
        )
        .expect("statistic");
    // 两次都没出副产物 → 计数 2 / pace 2 ⇒ 恢复一次心情（ap_cost_per = 360000）。
    synth_with_rolls(&mut state, &package, &formulas, "1", 2, &[0.99]);
    assert_eq!(ap_of(&mut state, "167"), 8_640_000 - 2 * 360_000 + 360_000);
    assert_eq!(
        state.get_i64(&[
            "building", "rooms", "WORKSHOP", "slot_32", "statistic", "noAddition",
        ]),
        Some(0)
    );
    // 预置计数 1：再两次没有副产物 → 计数 3 / pace 2 ⇒ 恢复一次、余 1。
    state
        .set_i64(
            &["building", "rooms", "WORKSHOP", "slot_32", "statistic", "noAddition"],
            1,
        )
        .expect("statistic");
    state
        .set_i64(&["building", "chars", "167", "ap"], 8_640_000)
        .expect("ap");
    synth_with_rolls(&mut state, &package, &formulas, "1", 2, &[0.99]);
    assert_eq!(ap_of(&mut state, "167"), 8_640_000 - 2 * 360_000 + 360_000);
    assert_eq!(
        state.get_i64(&[
            "building", "rooms", "WORKSHOP", "slot_32", "statistic", "noAddition",
        ]),
        Some(1)
    );
}

#[test]
fn item_catalog_maps_names_and_rarities() {
    let Some((package, _formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let catalog = load_item_catalog(&package);
    assert_eq!(catalog.len(), 1593, "item_table.Items 全部物品");
    assert_eq!(catalog.id_by_name("聚酸酯组"), Some("30033"));
    assert_eq!(catalog.id_by_name("固源岩组"), Some("30013"));
    assert_eq!(catalog.rarity("30013"), Some(2));
    assert_eq!(catalog.rarity("30014"), Some(3), "提纯源岩 = T3");
    assert_eq!(catalog.rarity("3112"), Some(1));
    assert_eq!(catalog.rarity("nope"), None);
}

#[test]
fn forced_drop_parses_real_buff_descriptions() {
    let Some((package, _formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    // char_4040_rockr：「产出 T3 品质的副产品时，副产品必定为聚酸酯组」
    let rockr = active_buffs(&package, "char_4040_rockr", 90, 2, "WORKSHOP", false);
    let drop = forced_drop_from_buffs(&rockr, "F_EVOLVE").expect("forced drop rule");
    assert_eq!(drop.tier, 3);
    assert_eq!(drop.item_name, "聚酸酯组");
    assert!(
        forced_drop_from_buffs(&rockr, "F_BUILDING").is_none(),
        "targets F_EVOLVE 不应作用于制造类配方"
    );
    let serum = active_buffs(&package, "char_489_serum", 90, 2, "WORKSHOP", false);
    assert_eq!(
        forced_drop_from_buffs(&serum, "F_EVOLVE").map(|drop| drop.item_name),
        Some("异铁组".to_string())
    );
}

#[test]
fn forced_drop_replacement_checks_tier_and_name() {
    let Some((package, _formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let catalog = load_item_catalog(&package);
    let drop = forced_drop_from_buffs(
        &active_buffs(&package, "char_4040_rockr", 90, 2, "WORKSHOP", false),
        "F_EVOLVE",
    )
    .expect("rule");
    // 30014 是 T3 → 替换成聚酸酯组 30033。
    assert_eq!(
        forced_drop_item("30014", Some(&drop), &catalog),
        "30033".to_string()
    );
    // 3112 是 T1 → 不替换。
    assert_eq!(
        forced_drop_item("3112", Some(&drop), &catalog),
        "3112".to_string()
    );
    // 名称查不到 → 保留原产物。
    let unknown = dtnext_rules::ForcedDrop {
        tier: 3,
        item_name: "不存在的物品".to_string(),
    };
    assert_eq!(
        forced_drop_item("30014", Some(&unknown), &catalog),
        "30014".to_string()
    );
    // 没有规则 → 原样返回。
    assert_eq!(forced_drop_item("30014", None, &catalog), "30014".to_string());
}

/// 给 formula 12（W_EVOLVE，成本 30084/30094/30104 各 1、手续费 1000、心情 2 880 000）备料。
fn prepare_formula_12(state: &mut PlayerState) {
    for item in ["30084", "30094", "30104"] {
        state.set_i64(&["inventory", item], 3).expect("material");
    }
}

#[test]
fn forced_drop_replaces_the_rolled_bonus_in_synthesis() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(formula) = formulas.get("12") else {
        eprintln!("skip: formula 12 missing");
        return;
    };
    // 用权重算出「命中池里第 index 件」所需的 roll 值（roll 0.0 先保证概率判定必中）。
    let index = 0usize;
    let total: i64 = formula.extra_outcome_group.iter().map(|item| item.weight.max(1)).sum();
    let before: i64 = formula
        .extra_outcome_group
        .iter()
        .take(index)
        .map(|item| item.weight.max(1))
        .sum();
    let weight = formula.extra_outcome_group[index].weight.max(1);
    let pick = (before as f64 + weight as f64 * 0.5) / total as f64;
    let picked = formula.extra_outcome_group[index].item_id.clone();
    let rolls = [0.0, pick];

    // 有「必定为 X」技能：产物换成聚酸酯组（30033）。
    let Some(mut with_drop) = real_state() else { return };
    prepare_formula_12(&mut with_drop);
    let forced_base = with_drop.inventory_count("30033");
    station(&mut with_drop, 999, "char_4040_rockr");
    let outcome = synth_with_rolls(&mut with_drop, &package, &formulas, "12", 1, &rolls);
    assert_eq!(outcome.applied, 1);
    assert_eq!(
        with_drop.inventory_count("30033"),
        forced_base + 1,
        "T3 副产物被替换成聚酸酯组"
    );
    assert_eq!(
        with_drop.inventory_count(&picked),
        0,
        "被替换后池中物品不再产出"
    );

    // 无该技能：保留池里抽中的原产物。
    let Some(mut without_drop) = real_state() else { return };
    prepare_formula_12(&mut without_drop);
    let picked_base = without_drop.inventory_count(&picked);
    station(&mut without_drop, 224, "char_003_kalts");
    synth_with_rolls(&mut without_drop, &package, &formulas, "12", 1, &rolls);
    assert_eq!(
        without_drop.inventory_count(&picked),
        picked_base + 1,
        "无替换技能时产出池中抽中的物品"
    );
}


#[test]
fn dorm_probability_threshold_comes_from_the_description() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let formula = formulas.get("12").expect("formula 12");
    // char_271_spikes：dorm[000]（阈值 4 点，无 phase）+ dorm[001]（阈值 20 点，E1），targets F_EVOLVE
    let buffs = active_buffs(&package, "char_271_spikes", 1, 1, "WORKSHOP", false);
    assert!(!buffs.is_empty(), "spikes 应有宿舍概率技能");
    let below_four = WorkshopProbContext {
        dorm_aps: vec![3 * 360_000, 3 * 360_000],
        ..WorkshopProbContext::default()
    };
    let between = WorkshopProbContext {
        dorm_aps: vec![6 * 360_000, 6 * 360_000, 6 * 360_000],
        ..WorkshopProbContext::default()
    };
    let none_low = WorkshopProbContext {
        dorm_aps: vec![24 * 360_000, 24 * 360_000],
        ..WorkshopProbContext::default()
    };
    let near = extra_outcome_multiplier(&buffs, formula, &below_four);
    assert!((near - 1.1).abs() < 1e-9, "阈值 4 点 2 人 → 1.10，实际 {near}");
    let twenty = extra_outcome_multiplier(&buffs, formula, &between);
    assert!((twenty - 1.15).abs() < 1e-9, "阈值 20 点 3 人 → 1.15，实际 {twenty}");
    assert_eq!(extra_outcome_multiplier(&buffs, formula, &none_low), 1.0);
}

#[test]
fn resource_point_skills_scale_the_probability() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let formula = formulas.get("12").expect("formula 12");
    let buffs = active_buffs(&package, "char_458_rfrost", 90, 2, "WORKSHOP", false);
    let bare = WorkshopProbContext::default();
    assert!((extra_outcome_multiplier(&buffs, formula, &bare) - 1.5).abs() < 1e-9);
    let mut points = WorkshopProbContext::default();
    points.resource_points.insert("bd_ash".to_string(), 3);
    points.resource_points.insert("bd_tachanka".to_string(), 4);
    let boosted = extra_outcome_multiplier(&buffs, formula, &points);
    assert!((boosted - 1.8).abs() < 1e-9, "3 点情报储备 + 4 瓶乌萨斯特饮 → 1.80，实际 {boosted}");
}

#[test]
fn named_dorm_condition_requires_the_char_in_a_dorm() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let formula = formulas.get("12").expect("formula 12");
    // char_4162_cathy：workshop_proc_probability&ext[001]，若白铁进驻在宿舍 +10%
    let buffs = active_buffs(&package, "char_4162_cathy", 90, 2, "WORKSHOP", false);
    assert!(!buffs.is_empty(), "cathy 应有 &ext 概率技能");
    let bare = WorkshopProbContext::default();
    assert!((extra_outcome_multiplier(&buffs, formula, &bare) - 1.5).abs() < 1e-9);
    let mut with_whiter = WorkshopProbContext::default();
    with_whiter.dorm_names.insert("白铁".to_string());
    let boosted = extra_outcome_multiplier(&buffs, formula, &with_whiter);
    assert!((boosted - 1.6).abs() < 1e-9, "白铁在宿舍 → 1.60，实际 {boosted}");
}

#[test]
fn probability_context_reads_dorms_and_room_resource_points() {
    let Some((package, _formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let names = load_char_names(&package);
    let ctx = workshop_prob_context(&mut state, &names, Some(&package));
    assert_eq!(ctx.dorm_aps.len(), 12, "真实存档宿舍在岗 5+5+2");
    assert!(!ctx.dorm_names.is_empty(), "宿舍成员名字应可解析");
    assert_eq!(ctx.point("bd_malist"), 64, "工程机器人：min(64, 设施等级和 73)");
    assert_eq!(ctx.point("bd_ash"), 0);
    // 存量回退口径：不传内容包时读房间 buff.point（官方存档同样 64）。
    let stored = workshop_prob_context(&mut state, &names, None);
    assert_eq!(stored.point("bd_malist"), 64);
}


/// `workshop_formula_cost2`：同一技能两段——副产物概率 + 「N 以上配方 -X 心情」。
#[test]
fn cost2_combines_probability_and_threshold_cost() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    let f12 = formulas.get("12").expect("formula 12");
    let ctx = WorkshopProbContext::default();
    // blemsh E2（cost2[000]）：精英材料概率 +40%，8 点以上 -4 → 12 号配方 8 点变 4 点。
    let blemsh = active_buffs(&package, "char_423_blemsh", 90, 2, "WORKSHOP", false);
    assert_eq!(effective_ap_cost_with(&blemsh, f12, &ctx), 1_440_000);
    assert!(
        (extra_outcome_multiplier(&blemsh, f12, &ctx) - 1.4).abs() < 1e-9,
        "概率段应乘 1.4"
    );
    // ju E2（cost2[111]）：概率 +80%，4 点以上 -2 → 8 点变 6 点。
    let ju = active_buffs(&package, "char_4221_ju", 90, 2, "WORKSHOP", false);
    assert_eq!(effective_ap_cost_with(&ju, f12, &ctx), 2_160_000);
    assert!((extra_outcome_multiplier(&ju, f12, &ctx) - 1.8).abs() < 1e-9);
}

/// `workshop_formula_cost&dorm`：宿舍内心情低于 12 点的在岗干员达到 10 名才让 4 点档 -1。
#[test]
fn dorm_conditioned_cost_needs_ten_low_mood_chars() {
    let Some((package, formulas)) = formulas() else {
        eprintln!("skip: content package not built");
        return;
    };
    // formula 15 是 4 点心情的 W_EVOLVE 配方（formula 5 是 W_BUILDING，会被 F_EVOLVE 过滤）。
    let f15 = formulas.get("15").expect("formula 15（4 点心情的精英材料）");
    assert_eq!(f15.ap_cost, 1_440_000, "15 号配方原始心情消耗应为 4 点");
    let ironmn = active_buffs(&package, "char_4072_ironmn", 90, 0, "WORKSHOP", false);
    // 9 名低心情：未达门槛，保持 4 点。
    let nine = WorkshopProbContext {
        dorm_aps: vec![3_600_000; 9],
        ..WorkshopProbContext::default()
    };
    assert_eq!(effective_ap_cost_with(&ironmn, f15, &nine), 1_440_000);
    // 10 名低心情（10 点 < 12 点）：-1 点。
    let ten = WorkshopProbContext {
        dorm_aps: vec![3_600_000; 10],
        ..WorkshopProbContext::default()
    };
    assert_eq!(effective_ap_cost_with(&ironmn, f15, &ten), 1_080_000);
    // 心情 14 点（5,040,000 AP）不算「12 点以下」→ 不生效。
    let high = WorkshopProbContext {
        dorm_aps: vec![5_040_000; 10],
        ..WorkshopProbContext::default()
    };
    assert_eq!(effective_ap_cost_with(&ironmn, f15, &high), 1_440_000);
}
