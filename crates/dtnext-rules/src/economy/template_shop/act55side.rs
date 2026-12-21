use serde_json::Value;

use super::catalog::{self, furniture, material, rarity_shop, Group, Token, PRICES_250};
use crate::act55side::{COIN, SHOP};

const START: i64 = 1_793_487_600;
const REWARD_END: i64 = 1_795_895_999;

// 「炮火所掩埋的」首开库存与价格见 PRTS，商品键沿用同类模板商店编号。
const RETRO: Group = Group::new(&[
    ("char_151_myrtle@epoque#12", "CHAR_SKIN", 1, 500, 1),
    ("char_492_quercu@epoque#17", "CHAR_SKIN", 1, 500, 1),
]);
const GOLD: Group = Group::new(&[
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
]);
const PURPLE: Group = Group::new(&[
    material("mod_update_token_2", 15, 10),
    material("mod_update_token_1", 5, 60),
    material("30013", 7, 15),
    material("30043", 10, 15),
    material("31043", 12, 15),
    material("31073", 12, 15),
]).with_extra(catalog::FULL_SUPPLIES);
const GRAY: Group = catalog::BASIC_MATERIALS.with_extra(&[
    material("3281", 6, 5),
    ("3401", "MATERIAL", 10, 2, 200),
]);

pub(super) fn catalog() -> Value {
    let mut groups = [RETRO, GOLD, PURPLE, GRAY, catalog::UNLIMITED];
    groups[1].tokens = &[Token {
        progress_id: "char_dminon_progress",
        item: "p_char_4246_dminon",
        name: "国度的信物",
        prices: PRICES_250,
    }];
    rarity_shop(SHOP, "炮火所掩埋的", COIN, START, REWARD_END, Some(START), &groups)
}
