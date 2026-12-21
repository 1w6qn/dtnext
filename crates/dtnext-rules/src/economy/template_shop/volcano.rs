use serde_json::{json, Value};

use super::catalog::{furniture, material, rarity_shop, Group, Offer, Token, PRICES_200};
use crate::act27side::event::ORIGINAL_SHOP;

// 首开货单取自 PRTS《火山旅梦》“纯白火山”，商品编号与官服历史购买记录对照。
const GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    material("mod_unlock_token", 75, 3),
    material("30125", 100, 5),
    material("30014", 25, 10),
    material("31064", 30, 10),
    material("30084", 35, 10),
    material("31034", 40, 10),
    furniture("furni_coastCottage_singletable_01", 70),
    furniture("furni_coastCottage_minifridge_01", 70),
    furniture("furni_coastCottage_volcacurtain_01", 75),
    furniture("furni_coastCottage_shopsign_01", 100),
    ("furni_coastCottage_swivelchair_01", "FURN", 1, 45, 2),
];
const PURPLE: &[Offer] = &[
    material("mod_update_token_2", 15, 10),
    material("mod_update_token_1", 5, 60),
    material("30033", 8, 15),
    material("31013", 12, 15),
    material("31053", 12, 15),
    material("31063", 12, 15),
    ("4001", "GOLD", 5_000, 7, 120),
    ("2004", "CARD_EXP", 2, 5, 30),
    ("2003", "CARD_EXP", 2, 3, 50),
    ("2002", "CARD_EXP", 2, 1, 150),
    material("3303", 4, 25),
    material("3302", 2, 50),
];
const GRAY: &[Offer] = &[
    material("30012", 2, 40),
    material("30022", 3, 30),
    material("30032", 3, 30),
    material("30042", 3, 25),
    material("30052", 3, 25),
    material("30062", 4, 20),
    material("3221", 6, 5),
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
