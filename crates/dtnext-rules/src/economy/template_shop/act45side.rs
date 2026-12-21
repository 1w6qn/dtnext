use serde_json::Value;

use super::catalog::{furniture, material, rarity_shop, Group, Offer, Token, PRICES_200};
use crate::act45side::COIN;
pub(super) use crate::act45side::SHOP_ID;

const START: i64 = 1_756_958_400;
const REWARD_END: i64 = 1_758_743_999;

// 首开货单见 PRTS「无忧梦呓」oldid=438905，分组和阶梯键沿用同类商店命名。
const GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    material("mod_unlock_token", 75, 2),
    material("30115", 100, 5),
    material("30054", 35, 10),
    material("31034", 40, 10),
    material("31064", 30, 10),
    furniture("furni_dreamCastle_carpet_01", 75),
    furniture("furni_dreamCastle_bookcase_02", 65),
    furniture("furni_dreamCastle_table_01", 55),
    ("furni_dreamCastle_chair_02", "FURN", 1, 30, 5),
];
const PURPLE: &[Offer] = &[
    material("mod_update_token_2", 15, 10),
    material("mod_update_token_1", 5, 60),
    material("30013", 7, 15),
    material("30043", 10, 10),
    ("4001", "GOLD", 5_000, 7, 100),
    ("2004", "CARD_EXP", 2, 5, 25),
    ("2003", "CARD_EXP", 2, 3, 50),
    ("2002", "CARD_EXP", 2, 1, 120),
    material("3303", 4, 25),
    material("3302", 2, 50),
];
const GRAY: &[Offer] = &[
    material("30022", 3, 25),
    material("30042", 3, 25),
    material("30062", 4, 25),
    material("3221", 6, 5),
    material("3281", 6, 5),
    ("3401", "MATERIAL", 10, 2, 200),
];
const UNLIMITED: &[Offer] = &[
    material("30083", 30, -1),
    material("30073", 25, -1),
    ("4001", "GOLD", 20, 1, -1),
];

pub(super) fn catalog() -> Value {
    let mut groups = [GOLD, PURPLE, GRAY, UNLIMITED].map(Group::new);
    groups[0].tokens = &[
        Token {
            progress_id: "char_amoris_progress",
            item: "p_char_4185_amoris",
            name: "祐天寺若麦的信物",
            prices: PRICES_200,
        },
        Token {
            progress_id: "char_tmoris_progress",
            item: "p_char_4186_tmoris",
            name: "八幡海铃的信物",
            prices: PRICES_200,
        },
    ];
    rarity_shop(SHOP_ID, "卡尔顿美术馆", COIN, START, REWARD_END, Some(START), &groups)
}
