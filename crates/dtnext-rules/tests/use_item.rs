//! useItem 规则在真实内容包上的行为（内容包缺失则跳过，便于纯代码仓库跑测试）。

use std::path::PathBuf;

use dtnext_data::Package;
use dtnext_rules::{item::item_type_name, use_item, UseItemRequest};
use dtnext_state::PlayerState;

const HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";

fn open_pkg() -> Option<Package> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/pkg")
        .join(HASH);
    if !dir.join("manifest.json").is_file() {
        eprintln!("skip: 内容包不存在 {}", dir.display());
        return None;
    }
    Some(Package::open(dir).expect("open package"))
}

fn seeded() -> PlayerState {
    let mut state = PlayerState::default_minimal();
    state.set_i64(&["inventory", "30011"], 10).unwrap();
    state.set_i64(&["status", "gold"], 1000).unwrap();
    state.set_i64(&["consumable", "itempack_mod_6", "", "count"], 2).unwrap();
    state
}

#[test]
fn material_use_deducts_inventory_and_reports_delta() {
    let Some(pkg) = open_pkg() else { return };
    let mut state = seeded();
    let before = state.version();

    let out = use_item(&pkg, &mut state, 1_700_000_000, &UseItemRequest::new("30011", None, 3))
        .expect("use material");
    assert!(out.items.is_empty(), "普通材料无产出");
    assert_eq!(state.inventory_count("30011"), 7);
    assert!(state.version() > before, "状态变更应升版本");

    let delta = state.take_delta_json().expect("有脏分区");
    assert!(delta.contains("\"inventory\""), "delta 应含 inventory 分区: {delta}");
    assert!(delta.contains("30011"));
    assert!(state.take_delta_json().is_none(), "delta 读取后应清空");
}

#[test]
fn insufficient_balance_is_rejected_without_mutation() {
    let Some(pkg) = open_pkg() else { return };
    let mut state = seeded();
    let before = state.version();

    let err = use_item(&pkg, &mut state, 1_700_000_000, &UseItemRequest::new("30011", None, 99))
        .expect_err("余额不足应报错");
    assert_eq!(err.status(), 400);
    assert_eq!(err.code(), "BAD_REQUEST");
    assert!(err.message().contains("物品不足"), "文案: {}", err.message());
    assert_eq!(state.version(), before, "失败不产生状态变更");
    assert_eq!(state.inventory_count("30011"), 10);
}

#[test]
fn pack_grants_content_multiplied_by_uses() {
    let Some(pkg) = open_pkg() else { return };
    let mut state = seeded();

    let out = use_item(&pkg, &mut state, 1_700_000_000, &UseItemRequest::new("itempack_mod_6", Some(String::new()), 1))
        .expect("use pack");
    let ids: Vec<&str> = out.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["mod_unlock_token", "mod_update_token_2", "mod_update_token_1"]);
    let counts: Vec<i64> = out.items.iter().map(|i| i.count).collect();
    assert_eq!(counts, [12, 20, 60]);
    assert_eq!(state.inventory_count("mod_unlock_token"), 12);
    assert_eq!(state.inventory_count("mod_update_token_1"), 60);
    // 本体消耗：2 → 1
    assert_eq!(
        state.get_i64(&["consumable", "itempack_mod_6", "", "count"]),
        Some(1)
    );

    // 再用 1 份 → 内容物再乘一次
    let out = use_item(&pkg, &mut state, 1_700_000_000, &UseItemRequest::new("itempack_mod_6", Some(String::new()), 1))
        .expect("use pack again");
    assert_eq!(out.items[0].count, 12);
    assert_eq!(state.inventory_count("mod_unlock_token"), 24);
    assert_eq!(
        state.get_i64(&["consumable", "itempack_mod_6", "", "count"]),
        Some(0)
    );
}

#[test]
fn unknown_item_and_bad_count_are_rejected() {
    let Some(pkg) = open_pkg() else { return };
    let mut state = seeded();

    let err = use_item(&pkg, &mut state, 0, &UseItemRequest::new("no_such_item", None, 1))
        .expect_err("未知物品");
    assert!(err.message().contains("物品不存在"), "文案: {}", err.message());

    let err = use_item(&pkg, &mut state, 0, &UseItemRequest::new("30011", None, 0))
        .expect_err("数量为 0");
    assert!(err.message().contains("数量必须为正整数"));
}

#[test]
fn item_type_is_resolved_from_table() {
    let Some(pkg) = open_pkg() else { return };
    assert_eq!(item_type_name(&pkg, "30011").as_deref(), Some("MATERIAL"));
    assert_eq!(item_type_name(&pkg, "itempack_mod_6").as_deref(), Some("ITEM_PACK"));
    assert_eq!(item_type_name(&pkg, "ap_supply_lt_60").as_deref(), Some("AP_SUPPLY"));
}
