use serde_json::{json, Value};

use super::catalog::{rarity_shop, Group, Offer, Token, PRICES_200};
use crate::act27side::event::ORIGINAL_SHOP;

// 首开货单取自 PRTS《火山旅梦》“纯白火山”，商品编号与官服历史购买记录对照。
const GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    ("mod_unlock_token", "MATERIAL", 1, 75, 3),
    ("30125", "MATERIAL", 1, 100, 5),
    ("30014", "MATERIAL", 1, 25, 10),
    ("31064", "MATERIAL", 1, 30, 10),
    ("30084", "MATERIAL", 1, 35, 10),
    ("31034", "MATERIAL", 1, 40, 10),
    ("furni_coastCottage_singletable_01", "FURN", 1, 70, 1),
    ("furni_coastCottage_minifridge_01", "FURN", 1, 70, 1),
    ("furni_coastCottage_volcacurtain_01", "FURN", 1, 75, 1),
    ("furni_coastCottage_shopsign_01", "FURN", 1, 100, 1),
    ("furni_coastCottage_swivelchair_01", "FURN", 1, 45, 2),
];
const PURPLE: &[Offer] = &[
    ("mod_update_token_2", "MATERIAL", 1, 15, 10),
    ("mod_update_token_1", "MATERIAL", 1, 5, 60),
    ("30033", "MATERIAL", 1, 8, 15),
    ("31013", "MATERIAL", 1, 12, 15),
    ("31053", "MATERIAL", 1, 12, 15),
    ("31063", "MATERIAL", 1, 12, 15),
    ("4001", "GOLD", 5_000, 7, 120),
    ("2004", "CARD_EXP", 2, 5, 30),
    ("2003", "CARD_EXP", 2, 3, 50),
    ("2002", "CARD_EXP", 2, 1, 150),
    ("3303", "MATERIAL", 1, 4, 25),
    ("3302", "MATERIAL", 1, 2, 50),
];
const GRAY: &[Offer] = &[
    ("30012", "MATERIAL", 1, 2, 40),
    ("30022", "MATERIAL", 1, 3, 30),
    ("30032", "MATERIAL", 1, 3, 30),
    ("30042", "MATERIAL", 1, 3, 25),
    ("30052", "MATERIAL", 1, 3, 25),
    ("30062", "MATERIAL", 1, 4, 20),
    ("3221", "MATERIAL", 1, 6, 5),
    ("3401", "MATERIAL", 10, 2, 200),
    ("4001", "GOLD", 20, 1, -1),
];

pub(super) fn catalog() -> Value {
    const START: i64 = 1690862400;
    let mut groups = [GOLD, PURPLE, GRAY].map(Group::new);
    groups[0].tokens = &[Token {
        progress_id: "char_bryota_progress",
        item: "p_char_4106_bryota",
        name: "苍苔的信物",
        prices: PRICES_200,
    }];
    let mut shop = rarity_shop(
        ORIGINAL_SHOP,
        "“纯白火山”",
        "act27side_token_fur",
        START,
        1693252799,
        Some(START),
        &groups,
    );
    shop["iconColorCodes"] = json!("6a0f15");
    shop["buttonColorCodes"] = json!("da4d55");
    shop
}
