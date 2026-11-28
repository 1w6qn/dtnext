use serde_json::{json, Map, Value};

pub(super) use crate::act45side::SHOP_ID;
use crate::act45side::{COIN, ID};
const START: i64 = 1_756_958_400;
const REWARD_END: i64 = 1_758_743_999;

// 2025 年首开货单取自 PRTS《无忧梦呓》oldid=438905，物品 ID 对照客户端表。
// 商品编号按货单排列并与历史购买记录比对，分组和阶梯键沿用同类模板商店命名。
const TOKEN_PRICES: [i64; 5] = [200, 240, 280, 320, 360];
const TOKEN_GOODS: [(&str, &str, &str); 2] = [
    (
        "char_amoris_progress",
        "p_char_4185_amoris",
        "祐天寺若麦的信物",
    ),
    (
        "char_tmoris_progress",
        "p_char_4186_tmoris",
        "八幡海铃的信物",
    ),
];

// 物品 ID、类型、每份数量、单价和库存。库存 -1 表示不限购。
type Offer = (&'static str, &'static str, i64, i64, i64);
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
    let mut groups = Vec::new();
    let mut next_good = 1;
    for (index, offers) in [GOLD, PURPLE, GRAY, UNLIMITED].into_iter().enumerate() {
        let mut goods = Vec::new();
        let mut progress = Map::new();
        if index == 0 {
            for (progress_id, id, name) in TOKEN_GOODS {
                let tiers: Vec<_> = TOKEN_PRICES
                    .into_iter()
                    .enumerate()
                    .map(|(index, price)| {
                        json!({
                            "order": index + 1,
                            "price": price,
                            "displayName": name,
                            "item": {"id": id, "type": "MATERIAL", "count": 1},
                        })
                    })
                    .collect();
                progress.insert(progress_id.to_owned(), json!(tiers));
                goods.push(json!({
                    "goodId": format!("{ID}_{next_good}"),
                    "sortId": next_good,
                    "goodType": "PROGRESS",
                    "progressGoodId": progress_id,
                    "price": 0,
                    "availCount": 0,
                }));
                next_good += 1;
            }
        }
        for &(id, kind, count, price, stock) in offers {
            goods.push(json!({
                "goodId": format!("{ID}_{next_good}"),
                "sortId": next_good,
                "goodType": "NORMAL",
                "item": {"id": id, "type": kind, "count": count},
                "price": price,
                "availCount": stock,
            }));
            next_good += 1;
        }
        let group = index + 1;
        groups.push(json!({
            "shopGroupId": format!("{ID}_tag_{group}"),
            "sortId": group,
            "startTime": START,
            "shopGood": goods,
            "progressGoods": progress,
        }));
    }
    super::normalize_shop(
        SHOP_ID,
        &json!({
            "shopName": "卡尔顿美术馆",
            "type": "SHOP_RARITY_GROUP",
            "price": {"id": COIN, "type": "ACTIVITY_ITEM", "count": 1},
            "startTime": START,
            "endTime": REWARD_END,
            "shopGroup": groups,
        }),
    )
}
