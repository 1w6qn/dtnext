// 价格与库存取 PRTS 2023 首开和 2024 复刻货单，商品按货单顺序编号。

use dtnext_rules_core::activity::act25side::{
    ORIGINAL_COIN, ORIGINAL_SHOP, RERUN_COIN, RERUN_SHOP,
};
use serde_json::{Map, Value};

use super::catalog::{furniture, material, rarity_shop, Group, Offer, Token, PRICES_250};

const ORIGINAL_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        material("mod_unlock_token", 75, 3),
        material("30125", 100, 5),
        material("30054", 35, 10),
        material("30074", 30, 10),
        material("31044", 35, 10),
        material("31064", 30, 10),
    ],
    &[
        material("mod_update_token_2", 15, 10),
        material("mod_update_token_1", 5, 60),
        material("30013", 7, 15),
        material("30063", 15, 15),
        material("30103", 10, 15),
        material("31053", 12, 15),
        ("4001", "GOLD", 5000, 7, 120),
        ("2004", "CARD_EXP", 2, 5, 30),
        ("2003", "CARD_EXP", 2, 3, 50),
        ("2002", "CARD_EXP", 2, 1, 150),
        material("3303", 4, 25),
        material("3302", 2, 50),
    ],
    &[
        material("30012", 2, 40),
        material("30022", 3, 30),
        material("30032", 3, 30),
        material("30042", 3, 25),
        material("30052", 3, 25),
        material("30062", 4, 20),
        material("3271", 6, 5),
        ("3401", "MATERIAL", 10, 2, 200),
        ("4001", "GOLD", 20, 1, -1),
    ],
];
const RERUN_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        material("30125", 100, 1),
        material("30044", 40, 3),
        material("30074", 30, 3),
        material("31054", 35, 3),
    ],
    &[
        material("30043", 10, 5),
        material("31033", 10, 5),
        ("4001", "GOLD", 5000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        material("3303", 4, 10),
        material("3302", 2, 20),
    ],
    &[
        material("30022", 3, 8),
        material("30032", 3, 8),
        material("30052", 3, 8),
        material("3271", 6, 5),
        ("4001", "GOLD", 20, 1, -1),
    ],
];
const FURNITURE: &[Offer] = &[
    furniture("furni_cultureroom_storage_01", 60),
    furniture("furni_cultureroom_weatherstation_01", 60),
    furniture("furni_cultureroom_documentshelf_01", 80),
    furniture("furni_cultureroom_cultureshelf_01", 100),
    furniture("furni_cultureroom_floorlamp_01", 100),
    furniture("furni_cultureroom_longbench_01", 150),
    furniture("furni_cultureroom_plant_01", 200),
];

pub(super) fn add_fallbacks(shops: &mut Map<String, Value>) {
    for (shop, coin, start, end, offers) in [
        (
            ORIGINAL_SHOP,
            ORIGINAL_COIN,
            1_682_913_600_i64,
            1_685_303_999_i64,
            ORIGINAL_GROUPS,
        ),
        (
            RERUN_SHOP,
            RERUN_COIN,
            1_716_537_600_i64,
            1_717_703_999_i64,
            RERUN_GROUPS,
        ),
    ] {
        shops.entry(shop).or_insert_with(|| {
            let mut groups = offers.map(Group::new);
            groups[0].tokens = &[Token {
                progress_id: "char_slent2_progress",
                item: "p_char_1031_slent2",
                name: "淬羽赫默的信物",
                prices: PRICES_250,
            }];
            groups[0].furniture = FURNITURE;
            rarity_shop(shop, "专案联络处", coin, start, end, Some(start), &groups)
        });
    }
}
