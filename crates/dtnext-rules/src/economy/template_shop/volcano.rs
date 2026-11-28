use serde_json::{json, Value};

use crate::act27side::event::ORIGINAL_SHOP;

// 首开货单取自 PRTS《火山旅梦》“纯白火山”，商品编号与官服历史购买记录对照。
// 各项依次为物品 ID、类型、每份数量、单价和限购数。
type Offer = (&'static str, &'static str, i64, i64, i64);
const GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    ("mod_unlock_token", "MATERIAL", 1, 75, 3),
    ("30125", "MATERIAL", 1, 100, 5),
    ("30014", "MATERIAL", 1, 25, 10),
    ("31064", "MATERIAL", 1, 30, 10),
    ("30084", "MATERIAL", 1, 35, 10),
    ("31034", "MATERIAL", 1, 40, 10),
    ("furni_coastCottage_singletable_01", "FURN", 1, 70, 1),
    ("furni_coastCottage_minifridge_01", "FURN", 1, 70, 1),
    ("furni_coastCottage_volcacurtain_01", "FURN", 1, 75, 1),
    ("furni_coastCottage_shopsign_01", "FURN", 1, 100, 1),
    ("furni_coastCottage_swivelchair_01", "FURN", 1, 45, 2),
];
const PURPLE: &[Offer] = &[
    ("mod_update_token_2", "MATERIAL", 1, 15, 10),
    ("mod_update_token_1", "MATERIAL", 1, 5, 60),
    ("30033", "MATERIAL", 1, 8, 15),
    ("31013", "MATERIAL", 1, 12, 15),
    ("31053", "MATERIAL", 1, 12, 15),
    ("31063", "MATERIAL", 1, 12, 15),
    ("4001", "GOLD", 5_000, 7, 120),
    ("2004", "CARD_EXP", 2, 5, 30),
    ("2003", "CARD_EXP", 2, 3, 50),
    ("2002", "CARD_EXP", 2, 1, 150),
    ("3303", "MATERIAL", 1, 4, 25),
    ("3302", "MATERIAL", 1, 2, 50),
];
const GRAY: &[Offer] = &[
    ("30012", "MATERIAL", 1, 2, 40),
    ("30022", "MATERIAL", 1, 3, 30),
    ("30032", "MATERIAL", 1, 3, 30),
    ("30042", "MATERIAL", 1, 3, 25),
    ("30052", "MATERIAL", 1, 3, 25),
    ("30062", "MATERIAL", 1, 4, 20),
    ("3221", "MATERIAL", 1, 6, 5),
    ("3401", "MATERIAL", 10, 2, 200),
    ("4001", "GOLD", 20, 1, -1),
];

pub(super) fn catalog() -> Value {
    const START: i64 = 1690862400;
    const PROGRESS: &str = "char_bryota_progress";
    let tiers: Vec<_> = [200, 240, 280, 320, 360]
        .into_iter()
        .enumerate()
        .map(|(index, price)| {
            json!({
                "order": index + 1,
                "price": price,
                "displayName": "苍苔的信物",
                "item": {"id": "p_char_4106_bryota", "type": "MATERIAL", "count": 1},
            })
        })
        .collect();
    let mut groups = Vec::new();
    let mut next_id = 2;
    for (index, offers) in [GOLD, PURPLE, GRAY].into_iter().enumerate() {
        let mut goods = Vec::new();
        let mut progress = serde_json::Map::new();
        if index == 0 {
            progress.insert(PROGRESS.to_owned(), json!(tiers));
            goods.push(json!({
                "goodId": "act27side_1",
                "sortId": 1,
                "goodType": "PROGRESS",
                "progressGoodId": PROGRESS,
                "price": 0,
                "availCount": 0,
            }));
        }
        for &(item, ty, count, price, limit) in offers {
            goods.push(json!({
                "goodId": format!("act27side_{next_id}"),
                "sortId": next_id,
                "goodType": "NORMAL",
                "item": {"id": item, "type": ty, "count": count},
                "price": price,
                "availCount": limit,
            }));
            next_id += 1;
        }
        let stage = index + 1;
        groups.push(json!({
            "shopGroupId": format!("act27side_tag_{stage}"),
            "sortId": stage,
            "startTime": START,
            "shopGood": goods,
            "progressGoods": progress,
        }));
    }
    super::normalize_shop(
        ORIGINAL_SHOP,
        &json!({
            "shopId": ORIGINAL_SHOP,
            "shopName": "“纯白火山”",
            "type": "SHOP_RARITY_GROUP",
            "price": {"id": "act27side_token_fur", "type": "ACTIVITY_ITEM", "count": 1},
            "iconColorCodes": "6a0f15",
            "buttonColorCodes": "da4d55",
            "startTime": START,
            "endTime": 1693252799,
            "shopGroup": groups,
        }),
    )
}
