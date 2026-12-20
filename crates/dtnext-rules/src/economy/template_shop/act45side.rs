use serde_json::Value;

use super::catalog::{rarity_shop, Group, Offer, Token, PRICES_200};
use crate::act45side::COIN;
pub(super) use crate::act45side::SHOP_ID;

const START: i64 = 1_756_958_400;
const REWARD_END: i64 = 1_758_743_999;

// 首开货单见 PRTS「无忧梦呓」oldid=438905，分组和阶梯键沿用同类商店命名。
const GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    ("mod_unlock_token", "MATERIAL", 1, 75, 2),
    ("30115", "MATERIAL", 1, 100, 5),
    ("30054", "MATERIAL", 1, 35, 10),
    ("31034", "MATERIAL", 1, 40, 10),
    ("31064", "MATERIAL", 1, 30, 10),
    ("furni_dreamCastle_carpet_01", "FURN", 1, 75, 1),
    ("furni_dreamCastle_bookcase_02", "FURN", 1, 65, 1),
    ("furni_dreamCastle_table_01", "FURN", 1, 55, 1),
    ("furni_dreamCastle_chair_02", "FURN", 1, 30, 5),
];
const PURPLE: &[Offer] = &[
    ("mod_update_token_2", "MATERIAL", 1, 15, 10),
    ("mod_update_token_1", "MATERIAL", 1, 5, 60),
    ("30013", "MATERIAL", 1, 7, 15),
    ("30043", "MATERIAL", 1, 10, 10),
    ("4001", "GOLD", 5_000, 7, 100),
    ("2004", "CARD_EXP", 2, 5, 25),
    ("2003", "CARD_EXP", 2, 3, 50),
    ("2002", "CARD_EXP", 2, 1, 120),
    ("3303", "MATERIAL", 1, 4, 25),
    ("3302", "MATERIAL", 1, 2, 50),
];
const GRAY: &[Offer] = &[
    ("30022", "MATERIAL", 1, 3, 25),
    ("30042", "MATERIAL", 1, 3, 25),
    ("30062", "MATERIAL", 1, 4, 25),
    ("3221", "MATERIAL", 1, 6, 5),
    ("3281", "MATERIAL", 1, 6, 5),
    ("3401", "MATERIAL", 10, 2, 200),
];
const UNLIMITED: &[Offer] = &[
    ("30083", "MATERIAL", 1, 30, -1),
    ("30073", "MATERIAL", 1, 25, -1),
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
