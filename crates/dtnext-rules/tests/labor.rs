//! 基建无人机购买（M2 第三十五切片）：/building/buyLabor。
//!
//! 真实存档或内容包缺失时跳过（与其它 rules 测试一致）。
use dtnext_data::Package;
use dtnext_rules::{buy_labor, BuyLaborReject};
use dtnext_state::PlayerState;

const REAL_SAVE: &str = "D:/develop/DoctorateTs/data/user/databases/1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";

fn open_pkg() -> Option<Package> {
    Package::open(&format!("../../data/pkg/{PKG_HASH}")).ok()
}

fn real_state() -> Option<PlayerState> {
    let raw = std::fs::read_to_string(REAL_SAVE).ok()?;
    Some(PlayerState::from_save_str(&raw).expect("import real save"))
}

/// 真实存档：labor 100/225、ap 853、中枢 5 级 ⇒ 10 理智换 20 架。
#[test]
fn real_save_ap_purchase_adds_twenty_labor() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    state
        .set_i64(&["building", "status", "labor", "value"], 100)
        .expect("lower labor");
    let out = buy_labor(&mut state, Some(&package), None, Some(10)).expect("buy labor");
    assert!(out.applied, "应当购买成功: {out:?}");
    assert_eq!(out.ap_spent, 10);
    assert_eq!(out.diamond_spent, 0);
    assert_eq!(out.labor_gained, 20);
    assert_eq!(out.labor_value, 120);
    assert_eq!(state.get_i64(&["status", "ap"]), Some(843));
    assert_eq!(
        state.get_i64(&["building", "status", "labor", "value"]),
        Some(120)
    );
}

/// 封顶：220/225 时买 20 架只到账 5 架，费用照扣（与参考实现一致）。
#[test]
fn purchase_is_capped_at_max_value() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    state
        .set_i64(&["building", "status", "labor", "value"], 220)
        .expect("lower labor");
    let out = buy_labor(&mut state, Some(&package), Some(20), None).expect("buy labor");
    assert!(out.applied);
    assert_eq!(out.ap_spent, 10);
    assert_eq!(out.labor_gained, 5);
    assert_eq!(out.labor_value, 225);
    assert_eq!(state.get_i64(&["status", "ap"]), Some(843));
}

/// 理智不足：拒绝且不写任何字段。
#[test]
fn insufficient_ap_writes_nothing() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    state
        .set_i64(&["status", "ap"], 5)
        .expect("lower ap");
    let out = buy_labor(&mut state, Some(&package), Some(20), None).expect("buy labor");
    assert!(!out.applied);
    assert_eq!(out.reject, Some(BuyLaborReject::NotEnoughResource));
    assert_eq!(out.ap_spent, 0);
    assert_eq!(state.get_i64(&["status", "ap"]), Some(5));
    assert_eq!(
        state.get_i64(&["building", "status", "labor", "value"]),
        Some(225)
    );
}

/// 手数非正：拒绝（防负数绕过余额守卫）。
#[test]
fn non_positive_count_is_rejected() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let out = buy_labor(&mut state, Some(&package), Some(0), Some(0)).expect("buy labor");
    assert!(!out.applied);
    assert_eq!(out.reject, Some(BuyLaborReject::InvalidCount));
    assert_eq!(state.get_i64(&["status", "ap"]), Some(853));
}

/// 中枢未达 4 级：走源石路径，1 源石/次、+10 架。
#[test]
fn unlocked_control_charges_diamonds() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    state
        .set_i64(&["building", "roomSlots", "slot_34", "level"], 3)
        .expect("downgrade control");
    state
        .set_i64(&["building", "status", "labor", "value"], 100)
        .expect("lower labor");
    let out = buy_labor(&mut state, Some(&package), Some(2), None).expect("buy labor");
    assert!(out.applied);
    assert_eq!(out.diamond_spent, 2);
    assert_eq!(out.ap_spent, 0);
    assert_eq!(out.labor_gained, 20);
    assert_eq!(state.get_i64(&["status", "androidDiamond"]), Some(2));
    assert_eq!(
        state.get_i64(&["building", "status", "labor", "value"]),
        Some(120)
    );
}

/// 没有 labor 对象：fail-closed，不写入。
#[test]
fn missing_labor_is_rejected() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    state
        .set_value(
            &["building", "status"],
            serde_json::json!({ "workshop": {} }),
        )
        .expect("drop labor");
    let out = buy_labor(&mut state, Some(&package), Some(20), None).expect("buy labor");
    assert!(!out.applied);
    assert_eq!(out.reject, Some(BuyLaborReject::NoLabor));
    assert_eq!(state.get_i64(&["status", "ap"]), Some(853));
}
