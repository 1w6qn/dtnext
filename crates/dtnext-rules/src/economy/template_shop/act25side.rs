// 价格与库存取 PRTS 2023 首开和 2024 复刻货单，商品按货单顺序编号。

use dtnext_rules_core::activity::act25side::{
    ORIGINAL_COIN, ORIGINAL_SHOP, RERUN_COIN, RERUN_SHOP,
};
use serde_json::{Map, Value};

use super::catalog::{rarity_shop, Group, Offer, Token, PRICES_250};

const ORIGINAL_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("mod_unlock_token", "MATERIAL", 1, 75, 3),
        ("30125", "MATERIAL", 1, 100, 5),
        ("30054", "MATERIAL", 1, 35, 10),
        ("30074", "MATERIAL", 1, 30, 10),
        ("31044", "MATERIAL", 1, 35, 10),
        ("31064", "MATERIAL", 1, 30, 10),
    ],
    &[
        ("mod_update_token_2", "MATERIAL", 1, 15, 10),
        ("mod_update_token_1", "MATERIAL", 1, 5, 60),
        ("30013", "MATERIAL", 1, 7, 15),
        ("30063", "MATERIAL", 1, 15, 15),
        ("30103", "MATERIAL", 1, 10, 15),
        ("31053", "MATERIAL", 1, 12, 15),
        ("4001", "GOLD", 5000, 7, 120),
        ("2004", "CARD_EXP", 2, 5, 30),
        ("2003", "CARD_EXP", 2, 3, 50),
        ("2002", "CARD_EXP", 2, 1, 150),
        ("3303", "MATERIAL", 1, 4, 25),
        ("3302", "MATERIAL", 1, 2, 50),
    ],
    &[
        ("30012", "MATERIAL", 1, 2, 40),
        ("30022", "MATERIAL", 1, 3, 30),
        ("30032", "MATERIAL", 1, 3, 30),
        ("30042", "MATERIAL", 1, 3, 25),
        ("30052", "MATERIAL", 1, 3, 25),
        ("30062", "MATERIAL", 1, 4, 20),
        ("3271", "MATERIAL", 1, 6, 5),
        ("3401", "MATERIAL", 10, 2, 200),
        ("4001", "GOLD", 20, 1, -1),
    ],
];
const RERUN_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("30125", "MATERIAL", 1, 100, 1),
        ("30044", "MATERIAL", 1, 40, 3),
        ("30074", "MATERIAL", 1, 30, 3),
        ("31054", "MATERIAL", 1, 35, 3),
    ],
    &[
        ("30043", "MATERIAL", 1, 10, 5),
        ("31033", "MATERIAL", 1, 10, 5),
        ("4001", "GOLD", 5000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        ("3303", "MATERIAL", 1, 4, 10),
        ("3302", "MATERIAL", 1, 2, 20),
    ],
    &[
        ("30022", "MATERIAL", 1, 3, 8),
        ("30032", "MATERIAL", 1, 3, 8),
        ("30052", "MATERIAL", 1, 3, 8),
        ("3271", "MATERIAL", 1, 6, 5),
        ("4001", "GOLD", 20, 1, -1),
    ],
];
const FURNITURE: &[Offer] = &[
    ("furni_cultureroom_storage_01", "FURN", 1, 60, 1),
    ("furni_cultureroom_weatherstation_01", "FURN", 1, 60, 1),
    ("furni_cultureroom_documentshelf_01", "FURN", 1, 80, 1),
    ("furni_cultureroom_cultureshelf_01", "FURN", 1, 100, 1),
    ("furni_cultureroom_floorlamp_01", "FURN", 1, 100, 1),
    ("furni_cultureroom_longbench_01", "FURN", 1, 150, 1),
    ("furni_cultureroom_plant_01", "FURN", 1, 200, 1),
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
