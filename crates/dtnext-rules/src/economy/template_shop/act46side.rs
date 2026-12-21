//! 复刻货单取 PRTS r451253 和客户端物品表。协议商品、分组编号沿用首开命名规则推定。

use serde_json::{json, Value};

use super::catalog::{furniture, material, rarity_shop, Group, Offer, Token, PRICES_250};
pub(super) use crate::act46side::currency::{CURRENCIES, RERUN_SHOP};

const START: i64 = 1_795_291_200;
const END: i64 = 1_796_500_799;

const GROUPS: [&[Offer]; 4] = [
    &[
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
    ],
    &[
        material("31063", 12, 5),
        material("31103", 12, 5),
        ("4001", "GOLD", 5000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        material("3303", 4, 10),
        material("3302", 2, 20),
    ],
    &[
        material("30022", 3, 8),
        material("30042", 3, 8),
        material("30062", 4, 8),
        material("3271", 6, 5),
    ],
    &[
        material("30103", 40, -1),
        material("30093", 35, -1),
        material("30083", 30, -1),
        material("30073", 25, -1),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

pub(super) fn rerun_catalog() -> Value {
    let mut groups = GROUPS.map(Group::new);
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
