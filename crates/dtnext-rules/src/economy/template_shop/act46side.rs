//! 复刻货单取 PRTS r451253 和客户端物品表。协议商品、分组编号沿用首开命名规则推定。

use serde_json::{json, Value};

use super::catalog::{self, furniture, material, rarity_shop, Group, Token, PRICES_250};
pub(super) use crate::act46side::currency::{CURRENCIES, RERUN_SHOP};

const START: i64 = 1_795_291_200;
const END: i64 = 1_796_500_799;

const GROUPS: [Group; 4] = [
    Group::new(&[
        ("7003", "TKT_GACHA", 1, 150, 3),
        material("30165", 100, 1),
        material("30054", 35, 3),
        material("31034", 40, 3),
        material("31074", 40, 3),
        furniture("furni_tradeLounge_carpet_01", 55),
        furniture("furni_tradeLounge_projector_01", 65),
        furniture("furni_tradeLounge_coffeeTable_01", 70),
        furniture("furni_tradeLounge_wallpaper_01", 75),
        furniture("furni_tradeLounge_floor_01", 75),
    ]),
    Group::new(&[
        material("31063", 12, 5),
        material("31103", 12, 5),
    ]).with_extra(catalog::RERUN_SUPPLIES),
    Group::new(&[
        material("30022", 3, 8),
        material("30042", 3, 8),
        material("30062", 4, 8),
        material("3271", 6, 5),
    ]),
    catalog::UNLIMITED,
];

pub(super) fn rerun_catalog() -> Value {
    let mut groups = GROUPS;
    groups[0].tokens = &[Token {
        progress_id: "char_halo2_progress",
        item: "p_char_1047_halo2",
        name: "溯光星源的信物",
        prices: PRICES_250,
    }];
    let mut shop = rarity_shop(
        RERUN_SHOP,
        "观测站后勤处",
        CURRENCIES[1].2,
        START,
        END,
        None,
        &groups,
    );
    shop["iconColorCodes"] = json!("a42626");
    shop["buttonColorCodes"] = json!("a42626");
    shop
}
