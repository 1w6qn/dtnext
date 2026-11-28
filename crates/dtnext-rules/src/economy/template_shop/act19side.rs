//! 两期危险物品回收处的价格与库存取 PRTS r431323、r431328。商品编号
//! 按当期货架次序恢复，并与历史存档的商品键、购买量和信物档位交叉核对。

use serde_json::{json, Map, Value};

use crate::act19side::{ORIGINAL, RERUN};

pub(super) const ORIGINAL_SHOP: &str = "shop_act19side";
pub(super) const RERUN_SHOP: &str = "shop_act19sre";

const PROGRESS_ID: &str = "char_halo_progress";
const POTENTIAL_PRICES: [i64; 5] = [200, 240, 280, 320, 360];

// 每次兑换的数量、单价和库存。库存 -1 表示不限购。
type Offer = (&'static str, &'static str, i64, i64, i64);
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
    for (shop, edition, coin, start, end, groups) in [
        (
            ORIGINAL_SHOP,
            ORIGINAL,
            "act19side_token_reagents",
            1_657_008_000_i64,
            1_658_779_199_i64,
            ORIGINAL_GROUPS,
        ),
        (
            RERUN_SHOP,
            RERUN,
            "act19side_token_reagents_rep_1",
            1_689_667_200_i64,
            1_690_833_599_i64,
            RERUN_GROUPS,
        ),
    ] {
        if shops
            .get(shop)
            .and_then(|value| value.get("shopGroup"))
            .and_then(Value::as_object)
            .is_none_or(Map::is_empty)
        {
            shops.insert(
                shop.to_owned(),
                super::normalize_shop(shop, &catalog(shop, edition, coin, start, end, groups)),
            );
        }
    }
}

fn catalog(
    shop: &str,
    edition: &str,
    coin: &str,
    start: i64,
    end: i64,
    groups: [&[Offer]; 3],
) -> Value {
    let mut sort = 1;
    let mut shop_groups = Vec::new();
    for (index, offers) in groups.into_iter().enumerate() {
        let number = index + 1;
        let mut goods = Vec::new();
        let mut progress = Map::new();
        if number == 1 {
            goods.push(json!({
                "goodId": format!("{edition}_1"), "sortId": 1, "goodType": "PROGRESS",
                "progressGoodId": PROGRESS_ID, "price": 0, "availCount": 0,
            }));
            let tiers: Vec<_> = POTENTIAL_PRICES
                .into_iter()
                .enumerate()
                .map(|(index, price)| {
                    json!({
                        "order": index + 1, "price": price, "displayName": "星源的信物",
                        "item": {"id": "p_char_135_halo", "type": "MATERIAL", "count": 1},
                    })
                })
                .collect();
            progress.insert(PROGRESS_ID.to_owned(), Value::Array(tiers));
            sort += 1;
        }
        let furniture = if number == 1 { FURNITURE } else { &[] };
        for &(id, kind, count, price, stock) in offers.iter().chain(furniture) {
            goods.push(json!({
                "goodId": format!("{edition}_{sort}"), "sortId": sort, "goodType": "NORMAL",
                "item": {"id": id, "type": kind, "count": count},
                "price": price, "availCount": stock,
            }));
            sort += 1;
        }
        shop_groups.push(json!({
            "shopGroupId": format!("{edition}_tag_{number}"), "sortId": number,
            "startTime": start, "shopGood": goods, "progressGoods": progress,
        }));
    }
    json!({
        "shopId": shop, "shopName": "危险物品回收处", "type": "SHOP_RARITY_GROUP",
        "price": {"id": coin, "count": 1, "type": "ACTIVITY_ITEM"},
        "startTime": start, "endTime": end, "shopGroup": shop_groups,
    })
}
