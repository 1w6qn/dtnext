// 价格与库存取 PRTS r431323、r431328，商品编号按当期货架顺序恢复。

use serde_json::{Map, Value};

use super::catalog::{rarity_shop, Group, Offer, Token, PRICES_200};

pub(super) const ORIGINAL_SHOP: &str = "shop_act19side";
pub(super) const RERUN_SHOP: &str = "shop_act19sre";

const FURNITURE: &[Offer] = &[
    ("furni_rhineLab_ceiling_01", "FURN", 1, 100, 1),
    ("furni_rhineLab_plant_01", "FURN", 1, 85, 1),
    ("furni_rhineLab_trolley_01", "FURN", 1, 80, 1),
    ("furni_rhineLab_ceilingLight_01", "FURN", 1, 40, 1),
];
const ORIGINAL_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("mod_unlock_token", "MATERIAL", 1, 75, 2),
        ("30135", "MATERIAL", 1, 100, 5),
        ("30074", "MATERIAL", 1, 30, 10),
        ("31014", "MATERIAL", 1, 30, 10),
        ("31044", "MATERIAL", 1, 35, 10),
    ],
    &[
        ("mod_update_token_2", "MATERIAL", 1, 15, 10),
        ("mod_update_token_1", "MATERIAL", 1, 5, 60),
        ("30083", "MATERIAL", 1, 10, 15),
        ("31053", "MATERIAL", 1, 12, 10),
        ("4001", "GOLD", 5_000, 7, 100),
        ("2004", "CARD_EXP", 2, 5, 25),
        ("2003", "CARD_EXP", 2, 3, 50),
        ("2002", "CARD_EXP", 2, 1, 120),
        ("3303", "MATERIAL", 1, 4, 25),
        ("3302", "MATERIAL", 1, 2, 50),
    ],
    &[
        ("30022", "MATERIAL", 1, 3, 25),
        ("30032", "MATERIAL", 1, 3, 25),
        ("30052", "MATERIAL", 1, 3, 25),
        ("3251", "MATERIAL", 1, 6, 5),
        ("3401", "MATERIAL", 10, 2, 200),
        ("4001", "GOLD", 20, 1, -1),
    ],
];
const RERUN_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("30155", "MATERIAL", 1, 100, 1),
        ("30044", "MATERIAL", 1, 40, 3),
        ("31054", "MATERIAL", 1, 35, 3),
        ("31014", "MATERIAL", 1, 30, 3),
    ],
    &[
        ("30053", "MATERIAL", 1, 10, 5),
        ("31033", "MATERIAL", 1, 10, 5),
        ("4001", "GOLD", 5_000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        ("3303", "MATERIAL", 1, 4, 10),
        ("3302", "MATERIAL", 1, 2, 20),
    ],
    &[
        ("30012", "MATERIAL", 1, 2, 8),
        ("30042", "MATERIAL", 1, 3, 8),
        ("30062", "MATERIAL", 1, 4, 8),
        ("3251", "MATERIAL", 1, 6, 5),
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
