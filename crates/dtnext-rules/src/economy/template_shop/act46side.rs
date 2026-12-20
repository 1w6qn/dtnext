//! 复刻货单取 PRTS r451253 和客户端物品表。协议商品、分组编号沿用首开命名规则推定。

use serde_json::{json, Value};

use super::catalog::{rarity_shop, Group, Offer, Token, PRICES_250};
pub(super) use crate::act46side::currency::{CURRENCIES, RERUN_SHOP};

const START: i64 = 1_795_291_200;
const END: i64 = 1_796_500_799;

const GROUPS: [&[Offer]; 4] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("30165", "MATERIAL", 1, 100, 1),
        ("30054", "MATERIAL", 1, 35, 3),
        ("31034", "MATERIAL", 1, 40, 3),
        ("31074", "MATERIAL", 1, 40, 3),
        ("furni_tradeLounge_carpet_01", "FURN", 1, 55, 1),
        ("furni_tradeLounge_projector_01", "FURN", 1, 65, 1),
        ("furni_tradeLounge_coffeeTable_01", "FURN", 1, 70, 1),
        ("furni_tradeLounge_wallpaper_01", "FURN", 1, 75, 1),
        ("furni_tradeLounge_floor_01", "FURN", 1, 75, 1),
    ],
    &[
        ("31063", "MATERIAL", 1, 12, 5),
        ("31103", "MATERIAL", 1, 12, 5),
        ("4001", "GOLD", 5000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        ("3303", "MATERIAL", 1, 4, 10),
        ("3302", "MATERIAL", 1, 2, 20),
    ],
    &[
        ("30022", "MATERIAL", 1, 3, 8),
        ("30042", "MATERIAL", 1, 3, 8),
        ("30062", "MATERIAL", 1, 4, 8),
        ("3271", "MATERIAL", 1, 6, 5),
    ],
    &[
        ("30103", "MATERIAL", 1, 40, -1),
        ("30093", "MATERIAL", 1, 35, -1),
        ("30083", "MATERIAL", 1, 30, -1),
        ("30073", "MATERIAL", 1, 25, -1),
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
