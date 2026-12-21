use serde_json::Value;

use super::catalog::{furniture, material, rarity_shop, Group, Offer, Token, PRICES_250};
use crate::act55side::{COIN, SHOP};

const START: i64 = 1_793_487_600;
const REWARD_END: i64 = 1_795_895_999;

// 「炮火所掩埋的」首开库存与价格见 PRTS，商品键沿用同类模板商店编号。
const RETRO: &[Offer] = &[
    ("char_151_myrtle@epoque#12", "CHAR_SKIN", 1, 500, 1),
    ("char_492_quercu@epoque#17", "CHAR_SKIN", 1, 500, 1),
];
const GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    material("mod_unlock_token", 75, 3),
    material("30155", 100, 5),
    material("31024", 35, 10),
    material("31054", 35, 10),
    material("31084", 45, 10),
    material("31104", 35, 10),
    furniture("furni_tsarPalace_plant_01", 55),
    furniture("furni_tsarPalace_mirror_01", 55),
    furniture("furni_tsarPalace_shelf_02", 60),
    furniture("furni_tsarPalace_plant_02", 60),
    furniture("furni_tsarPalace_recordplayer_01", 50),
];
const PURPLE: &[Offer] = &[
    material("mod_update_token_2", 15, 10),
    material("mod_update_token_1", 5, 60),
    material("30013", 7, 15),
    material("30043", 10, 15),
    material("31043", 12, 15),
    material("31073", 12, 15),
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
    material("3281", 6, 5),
    ("3401", "MATERIAL", 10, 2, 200),
];
const UNLIMITED: &[Offer] = &[
    material("30103", 40, -1),
    material("30093", 35, -1),
    material("30083", 30, -1),
    material("30073", 25, -1),
    ("4001", "GOLD", 20, 1, -1),
];

pub(super) fn catalog() -> Value {
    let mut groups = [RETRO, GOLD, PURPLE, GRAY, UNLIMITED].map(Group::new);
    groups[1].tokens = &[Token {
        progress_id: "char_dminon_progress",
        item: "p_char_4246_dminon",
        name: "国度的信物",
        prices: PRICES_250,
    }];
    rarity_shop(SHOP, "炮火所掩埋的", COIN, START, REWARD_END, Some(START), &groups)
}
