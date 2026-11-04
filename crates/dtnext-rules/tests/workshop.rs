//! 加工站 buff 线格式投影：官方存档对拍 + 技能族投影用例。
//!
//! 真实存档 `D:/develop/DoctorateTs/data/user/databases/1.json` 的 `rooms.WORKSHOP` 只有
//! `slot_32`（L3，空槽 `charInstIds: [-1]`），官方 buff 为中性结构；内容包缺失时跳过。
use dtnext_data::Package;
use dtnext_rules::{apply_workshop_projection, neutral_workshop_buff, workshop_buff_for};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

const REAL_SAVE: &str = "D:/develop/DoctorateTs/data/user/databases/1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";

fn open_pkg() -> Option<Package> {
    Package::open(&format!("../../data/pkg/{PKG_HASH}")).ok()
}

fn real_state() -> Option<PlayerState> {
    let raw = std::fs::read_to_string(REAL_SAVE).ok()?;
    Some(PlayerState::from_save_str(&raw).expect("import real save"))
}

fn buff(state: &mut PlayerState) -> Value {
    state
        .get(&["building", "rooms", "WORKSHOP", "slot_32", "buff"])
        .expect("workshop buff")
}

#[test]
fn neutral_projection_matches_official_save() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: save not found");
        return;
    };
    // 官方存档已是中性结构 → 重算不应产生任何写入。
    let changed = apply_workshop_projection(&mut state, &package).expect("projection");
    assert_eq!(changed, 0, "空加工站的中性投影与官方值一致，不应写状态");
    assert_eq!(buff(&mut state), neutral_workshop_buff());
    // 再跑一次仍为幂等。
    assert_eq!(
        apply_workshop_projection(&mut state, &package).expect("projection"),
        0
    );
}

#[test]
fn stationed_char_rate_multiplies_by_percent() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: save not found");
        return;
    };
    // 224 = char_003_kalts（`workshop_proc_probability[040]`：任意材料 +70%，cond 1/0）。
    state
        .set_value(
            &["building", "roomSlots", "slot_32", "charInstIds"],
            json!([224]),
        )
        .expect("station char");
    assert_eq!(
        apply_workshop_projection(&mut state, &package).expect("projection"),
        1,
        "进驻后投影发生变化"
    );
    let value = buff(&mut state);
    for key in ["W_EVOLVE", "W_BUILDING", "W_ASC", "W_SKILL"] {
        assert_eq!(value["rate"][key], json!(1.7), "{key} 概率倍率 ×1.7");
    }
    assert_eq!(value["rate"]["all"], json!(1));
    // 其它字段保持中性。
    assert_eq!(value["cost"], json!({"type": "", "limit": 0, "reduction": 0}));
    assert_eq!(value["costFormula"], Value::Null);
}

#[test]
fn skill_families_project_to_their_fields() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // costForce：char_311_mudrok `workshop_formula_cost4[000]` 恒定为 2（精英材料）。
    let force = workshop_buff_for(&package, "char_311_mudrok", 90, 0);
    assert_eq!(
        force["costForce"],
        json!({"type": "W_EVOLVE", "cost": 2})
    );
    // costRe：char_248_mgllan `workshop_formula_cost[000]` 4 以上 -2。
    let re = workshop_buff_for(&package, "char_248_mgllan", 90, 2);
    assert_eq!(re["costRe"], json!({"type": "W_BUILDING", "from": 4, "change": -2}));
    // cost：char_131_flameb `workshop_formula_cost3` 无「以上」形态（limit 2 的配方 -1）。
    let cost = workshop_buff_for(&package, "char_421_crow", 90, 0);
    assert_eq!(cost["cost"], json!({"type": "W_SKILL", "limit": 2, "reduction": 1}));
    // costDevide：char_4067_lolxh 4 以上除以 4。
    let devide = workshop_buff_for(&package, "char_4067_lolxh", 90, 1);
    assert_eq!(
        devide["costDevide"],
        json!({"type": "W_BUILDING", "limit": 4, "denominator": 4})
    );
    // recovery：char_293_thorns 每 2 次无副产品恢复一次心情。
    let recovery = workshop_buff_for(&package, "char_293_thorns", 90, 2);
    assert_eq!(
        recovery["recovery"],
        json!({"type": "W_BUILDING", "pace": 2, "recover": 0})
    );
    // goldFree：char_423_blemsh 减免龙门币消耗。
    let free = workshop_buff_for(&package, "char_423_blemsh", 90, 0);
    // 中性 goldFree 已含 `W_EVOLVE: 0`，减免后为 1（精英材料 = F_EVOLVE）。
    assert_eq!(free["goldFree"], json!({"W_EVOLVE": 1}));
}

#[test]
fn unsupported_family_leaves_neutral_shape() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // char_2014_nian `workshop_formula_cost[010]`「相应配方全部 +2 心情消耗」：参考实现不投影。
    let value = workshop_buff_for(&package, "char_2014_nian", 90, 0);
    assert_eq!(value["cost"], json!({"type": "", "limit": 0, "reduction": 0}));
    assert_eq!(value["costRe"], json!({"type": "", "from": 0, "change": 0}));
}
