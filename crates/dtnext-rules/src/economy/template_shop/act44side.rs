//! 「墟」特典中古市场。兑换数量、价格与库存取 PRTS 首开和 2026 复刻货单，
//! 营业窗口和物品 ID 取客户端内容表。复刻编号和目录元数据参考 OpenDoctoratePy
//! 的目录，首开编号按同类商店推定，两期均缺少可核对的官服目录抓包。

use serde_json::{json, Map, Value};

pub(super) const ORIGINAL_SHOP: &str = "shop_act44side";
pub(super) const RERUN_SHOP: &str = "shop_act44sre";

const PROGRESS_ID: &str = "char_makiri_progress";
const TOKEN_PRICES: [i64; 5] = [200, 240, 280, 320, 360];

// 物品 ID、类型、每次兑换数量、价格、库存（-1 为不限购）。
type Offer = (&'static str, &'static str, i64, i64, i64);

const ORIGINAL_GROUPS: [&[Offer]; 4] = [
    &[
        ("char_274_astesi@epoque#23", "CHAR_SKIN", 1, 500, 1),
        ("char_208_melan@epoque#1", "CHAR_SKIN", 1, 500, 1),
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("mod_unlock_token", "MATERIAL", 1, 75, 3),
        ("30145", "MATERIAL", 1, 100, 5),
        ("30044", "MATERIAL", 1, 40, 10),
        ("30094", "MATERIAL", 1, 35, 10),
        ("31044", "MATERIAL", 1, 35, 10),
        ("31064", "MATERIAL", 1, 30, 10),
    ],
    &[
        ("mod_update_token_2", "MATERIAL", 1, 15, 10),
        ("mod_update_token_1", "MATERIAL", 1, 5, 60),
        ("30063", "MATERIAL", 1, 15, 15),
        ("30103", "MATERIAL", 1, 15, 15),
        ("31013", "MATERIAL", 1, 12, 15),
        ("31073", "MATERIAL", 1, 12, 15),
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
        ("3211", "MATERIAL", 1, 6, 5),
        ("3401", "MATERIAL", 10, 2, 200),
    ],
    &[
        ("30083", "MATERIAL", 1, 30, -1),
        ("30073", "MATERIAL", 1, 25, -1),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

const RERUN_GROUPS: [&[Offer]; 4] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("30115", "MATERIAL", 1, 100, 1),
        ("30044", "MATERIAL", 1, 40, 3),
        ("31044", "MATERIAL", 1, 35, 3),
        ("31094", "MATERIAL", 1, 35, 3),
    ],
    &[
        ("30053", "MATERIAL", 1, 10, 5),
        ("31043", "MATERIAL", 1, 12, 5),
        ("4001", "GOLD", 5000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        ("3303", "MATERIAL", 1, 4, 10),
        ("3302", "MATERIAL", 1, 2, 20),
    ],
    &[
        ("30012", "MATERIAL", 1, 2, 8),
        ("30032", "MATERIAL", 1, 3, 8),
        ("30052", "MATERIAL", 1, 3, 8),
        ("3211", "MATERIAL", 1, 6, 5),
    ],
    &[
        ("30103", "MATERIAL", 1, 40, -1),
        ("30093", "MATERIAL", 1, 35, -1),
        ("30083", "MATERIAL", 1, 30, -1),
        ("30073", "MATERIAL", 1, 25, -1),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

const FURNITURE: &[Offer] = &[
    ("furni_odenShop_ceilingLight_03", "FURN", 1, 30, 1),
    ("furni_odenShop_bench_01", "FURN", 1, 60, 1),
    ("furni_odenShop_plant_01", "FURN", 1, 75, 1),
    ("furni_odenShop_wallpaper_01", "FURN", 1, 100, 1),
];

pub(super) fn add_fallbacks(shops: &mut Map<String, Value>) {
    for (shop, edition, coin, start, end, offers) in [
        (
            ORIGINAL_SHOP,
            "act44side",
            "act44side_token_ticket",
            1_754_107_200_i64,
            1_756_497_599_i64,
            ORIGINAL_GROUPS,
        ),
        (
            RERUN_SHOP,
            "act44sre",
            "act44side_token_ticket_rep_1",
            1_787_342_400_i64,
            1_788_551_999_i64,
            RERUN_GROUPS,
        ),
    ] {
        shops.entry(shop.to_owned()).or_insert_with(|| {
            let mut catalog = catalog(edition, coin, start, end, offers);
            if shop == RERUN_SHOP {
                catalog["iconColorCodes"] = json!("ca8d43");
                catalog["buttonColorCodes"] = json!("ca8d43");
                catalog["allPriceDict"] = json!([{"startTime": start, "maxPrice": 2913}]);
            }
            super::normalize_shop(shop, &catalog)
        });
    }
}

fn catalog(edition: &str, coin: &str, start: i64, end: i64, offers: [&[Offer]; 4]) -> Value {
    let mut next_good = 1;
    let groups: Vec<_> = offers
        .into_iter()
        .enumerate()
        .map(|(index, offers)| {
            let group = index + 1;
            let mut goods = Vec::new();
            let mut progress = Map::new();
            let furniture = if group == 1 {
                let tiers: Vec<_> = TOKEN_PRICES
                    .into_iter()
                    .enumerate()
                    .map(|(index, price)| {
                        json!({
                            "order": index + 1,
                            "price": price,
                            "displayName": "松桐的信物",
                            "item": {"id": "p_char_4199_makiri", "type": "MATERIAL", "count": 1},
                        })
                    })
                    .collect();
                progress.insert(PROGRESS_ID.to_owned(), json!(tiers));
                goods.push(json!({
                    "goodId": format!("{edition}_1"),
                    "sortId": 1,
                    "goodType": "PROGRESS",
                    "progressGoodId": PROGRESS_ID,
                    "price": 0,
                    "availCount": 0,
                }));
                next_good += 1;
                FURNITURE
            } else {
                &[]
            };
            for &(id, kind, count, price, stock) in offers.iter().chain(furniture) {
                goods.push(json!({
                    "goodId": format!("{edition}_{next_good}"),
                    "sortId": next_good,
                    "goodType": "NORMAL",
                    "item": {"id": id, "type": kind, "count": count},
                    "price": price,
                    "availCount": stock,
                }));
                next_good += 1;
            }
            json!({
                "shopGroupId": format!("{edition}_tag_{group}"),
                "sortId": group,
                "startTime": start,
                "shopGood": goods,
                "progressGoods": progress,
            })
        })
        .collect();
    json!({
        "shopName": "特典中古市场",
        "type": "SHOP_RARITY_GROUP",
        "price": {"id": coin, "type": "ACTIVITY_ITEM", "count": 1},
        "startTime": start,
        "endTime": end,
        "shopGroup": groups,
    })
}
