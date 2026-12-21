// 价格、库存与分组取 PRTS「愚人号」「愚人号2023」，阶梯键沿用存档的 char_lumen_progress。

use serde_json::{Map, Value};

use super::catalog::{furniture, material, rarity_shop, Group, Offer, Token, PRICES_250};
pub(super) use crate::act17side::{ORIGINAL_SHOP as ORIGINAL, REISSUE_SHOP as REISSUE};

const FURNITURE: &[Offer] = &[
    furniture("furni_goldBoat_wallpaper_01", 70),
    furniture("furni_goldBoat_floor_01", 70),
    furniture("furni_goldBoat_chair_01", 60),
    furniture("furni_goldBoat_carpet_L_01", 50),
    furniture("furni_goldBoat_carpet_S_01", 20),
    ("furni_goldBoat_ceilingDeco_S_01", "FURN", 1, 40, 2),
    ("furni_goldBoat_ceilingLight_S_01", "FURN", 1, 30, 2),
];

const ORIGINAL_GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    material("mod_unlock_token", 75, 3),
    material("30145", 100, 5),
    material("30094", 35, 10),
    material("30104", 35, 10),
    material("31014", 30, 10),
    material("30014", 25, 10),
];

const ORIGINAL_PURPLE: &[Offer] = &[
    material("31043", 12, 15),
    material("31033", 10, 15),
    material("30053", 10, 15),
    material("30073", 8, 15),
    ("4001", "GOLD", 5_000, 7, 120),
    ("2004", "CARD_EXP", 2, 5, 30),
    ("2003", "CARD_EXP", 2, 3, 50),
    ("2002", "CARD_EXP", 2, 1, 150),
    material("3303", 4, 25),
    material("3302", 2, 50),
];

const ORIGINAL_GRAY: &[Offer] = &[
    material("30012", 2, 40),
    material("30022", 3, 30),
    material("30032", 3, 30),
    material("30042", 3, 25),
    material("30052", 3, 25),
    material("30062", 4, 20),
    material("3261", 6, 5),
    ("3401", "MATERIAL", 10, 2, 200),
    ("4001", "GOLD", 20, 1, -1),
];

const REISSUE_GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    material("30115", 100, 1),
    material("30084", 35, 3),
    material("30044", 40, 3),
    material("30014", 70, 3),
];

const REISSUE_PURPLE: &[Offer] = &[
    material("30093", 12, 5),
    material("31013", 12, 5),
    ("4001", "GOLD", 5_000, 7, 20),
    ("2004", "CARD_EXP", 2, 5, 5),
    ("2003", "CARD_EXP", 2, 3, 10),
    ("2002", "CARD_EXP", 2, 1, 20),
    material("3303", 4, 10),
    material("3302", 2, 20),
];

const REISSUE_GRAY: &[Offer] = &[
    material("30012", 2, 8),
    material("30022", 3, 8),
    material("30052", 3, 8),
    material("3261", 6, 5),
    ("4001", "GOLD", 20, 1, -1),
];

pub(super) fn add_fallbacks(shops: &mut Map<String, Value>) {
    for (shop, coin, start, end, offers) in [
        (
            ORIGINAL,
            crate::act17side::ORIGINAL_COMPASS,
            1651388400,
            1653767999,
            [ORIGINAL_GOLD, ORIGINAL_PURPLE, ORIGINAL_GRAY],
        ),
        (
            REISSUE,
            crate::act17side::REISSUE_COMPASS,
            1681977600,
            1683143999,
            [REISSUE_GOLD, REISSUE_PURPLE, REISSUE_GRAY],
        ),
    ] {
        shops.entry(shop).or_insert_with(|| {
            let mut groups = offers.map(Group::new);
            groups[0].tokens = &[Token {
                progress_id: "char_lumen_progress",
                item: "p_char_4042_lumen",
                name: "流明的信物",
                prices: PRICES_250,
            }];
            groups[0].furniture = FURNITURE;
            rarity_shop(shop, "苦鳞酒馆", coin, start, end, Some(start), &groups)
        });
    }
}
