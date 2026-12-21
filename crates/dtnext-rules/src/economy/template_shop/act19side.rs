// 价格与库存取 PRTS r431323、r431328，商品编号按当期货架顺序恢复。

use serde_json::{Map, Value};

use super::catalog::{furniture, material, rarity_shop, Group, Offer, Token, PRICES_200};

pub(super) const ORIGINAL_SHOP: &str = "shop_act19side";
pub(super) const RERUN_SHOP: &str = "shop_act19sre";

const FURNITURE: &[Offer] = &[
    furniture("furni_rhineLab_ceiling_01", 100),
    furniture("furni_rhineLab_plant_01", 85),
    furniture("furni_rhineLab_trolley_01", 80),
    furniture("furni_rhineLab_ceilingLight_01", 40),
];
const ORIGINAL_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        material("mod_unlock_token", 75, 2),
        material("30135", 100, 5),
        material("30074", 30, 10),
        material("31014", 30, 10),
        material("31044", 35, 10),
    ],
    &[
        material("mod_update_token_2", 15, 10),
        material("mod_update_token_1", 5, 60),
        material("30083", 10, 15),
        material("31053", 12, 10),
        ("4001", "GOLD", 5_000, 7, 100),
        ("2004", "CARD_EXP", 2, 5, 25),
        ("2003", "CARD_EXP", 2, 3, 50),
        ("2002", "CARD_EXP", 2, 1, 120),
        material("3303", 4, 25),
        material("3302", 2, 50),
    ],
    &[
        material("30022", 3, 25),
        material("30032", 3, 25),
        material("30052", 3, 25),
        material("3251", 6, 5),
        ("3401", "MATERIAL", 10, 2, 200),
        ("4001", "GOLD", 20, 1, -1),
    ],
];
const RERUN_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        material("30155", 100, 1),
        material("30044", 40, 3),
        material("31054", 35, 3),
        material("31014", 30, 3),
    ],
    &[
        material("30053", 10, 5),
        material("31033", 10, 5),
        ("4001", "GOLD", 5_000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        material("3303", 4, 10),
        material("3302", 2, 20),
    ],
    &[
        material("30012", 2, 8),
        material("30042", 3, 8),
        material("30062", 4, 8),
        material("3251", 6, 5),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

pub(super) fn add_fallbacks(shops: &mut Map<String, Value>) {
    for (shop, coin, start, end, offers) in [
        (
            ORIGINAL_SHOP,
            "act19side_token_reagents",
            1_657_008_000_i64,
            1_658_779_199_i64,
            ORIGINAL_GROUPS,
        ),
        (
            RERUN_SHOP,
            "act19side_token_reagents_rep_1",
            1_689_667_200_i64,
            1_690_833_599_i64,
            RERUN_GROUPS,
        ),
    ] {
        if shops
            .get(shop)
            .and_then(|value| value["shopGroup"].as_object())
            .is_some_and(|groups| !groups.is_empty())
        {
            continue;
        }
        let mut groups = offers.map(Group::new);
        groups[0].tokens = &[Token {
            progress_id: "char_halo_progress",
            item: "p_char_135_halo",
            name: "星源的信物",
            prices: PRICES_200,
        }];
        groups[0].furniture = FURNITURE;
        shops.insert(
            shop.to_owned(),
            rarity_shop(shop, "危险物品回收处", coin, start, end, Some(start), &groups),
        );
    }
}
