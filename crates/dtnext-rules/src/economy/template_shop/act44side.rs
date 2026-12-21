// 价格与库存取 PRTS 首开及 2026 复刻货单。复刻编号参考 OpenDoctoratePy，首开编号按同类商店推定，均缺官服目录抓包。

use serde_json::{json, Map, Value};

use super::catalog::{furniture, material, rarity_shop, Group, Offer, Token, PRICES_200};

pub(super) const ORIGINAL_SHOP: &str = "shop_act44side";
pub(super) const RERUN_SHOP: &str = "shop_act44sre";

const ORIGINAL_GROUPS: [&[Offer]; 4] = [
    &[
        ("char_274_astesi@epoque#23", "CHAR_SKIN", 1, 500, 1),
        ("char_208_melan@epoque#1", "CHAR_SKIN", 1, 500, 1),
        ("7003", "TKT_GACHA", 1, 150, 3),
        material("mod_unlock_token", 75, 3),
        material("30145", 100, 5),
        material("30044", 40, 10),
        material("30094", 35, 10),
        material("31044", 35, 10),
        material("31064", 30, 10),
    ],
    &[
        material("mod_update_token_2", 15, 10),
        material("mod_update_token_1", 5, 60),
        material("30063", 15, 15),
        material("30103", 15, 15),
        material("31013", 12, 15),
        material("31073", 12, 15),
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
        material("3211", 6, 5),
        ("3401", "MATERIAL", 10, 2, 200),
    ],
    &[
        material("30083", 30, -1),
        material("30073", 25, -1),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

const RERUN_GROUPS: [&[Offer]; 4] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        material("30115", 100, 1),
        material("30044", 40, 3),
        material("31044", 35, 3),
        material("31094", 35, 3),
    ],
    &[
        material("30053", 10, 5),
        material("31043", 12, 5),
        ("4001", "GOLD", 5000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        material("3303", 4, 10),
        material("3302", 2, 20),
    ],
    &[
        material("30012", 2, 8),
        material("30032", 3, 8),
        material("30052", 3, 8),
        material("3211", 6, 5),
    ],
    &[
        material("30103", 40, -1),
        material("30093", 35, -1),
        material("30083", 30, -1),
        material("30073", 25, -1),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

const FURNITURE: &[Offer] = &[
    furniture("furni_odenShop_ceilingLight_03", 30),
    furniture("furni_odenShop_bench_01", 60),
    furniture("furni_odenShop_plant_01", 75),
    furniture("furni_odenShop_wallpaper_01", 100),
];

pub(super) fn add_fallbacks(shops: &mut Map<String, Value>) {
    for (shop, coin, start, end, offers) in [
        (
            ORIGINAL_SHOP,
            "act44side_token_ticket",
            1_754_107_200_i64,
            1_756_497_599_i64,
            ORIGINAL_GROUPS,
        ),
        (
            RERUN_SHOP,
            "act44side_token_ticket_rep_1",
            1_787_342_400_i64,
            1_788_551_999_i64,
            RERUN_GROUPS,
        ),
    ] {
        shops.entry(shop).or_insert_with(|| {
            let mut groups = offers.map(Group::new);
            groups[0].tokens = &[Token {
                progress_id: "char_makiri_progress",
                item: "p_char_4199_makiri",
                name: "松桐的信物",
                prices: PRICES_200,
            }];
            groups[0].furniture = FURNITURE;
            let mut catalog =
                rarity_shop(shop, "特典中古市场", coin, start, end, Some(start), &groups);
            if shop == RERUN_SHOP {
                catalog["iconColorCodes"] = json!("ca8d43");
                catalog["buttonColorCodes"] = json!("ca8d43");
                catalog["allPriceDict"] = json!([{"startTime": start, "maxPrice": 2913}]);
            }
            catalog
        });
    }
}
