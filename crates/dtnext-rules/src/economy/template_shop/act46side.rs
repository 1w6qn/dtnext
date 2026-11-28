//! 复刻货单取 PRTS r451253 和客户端物品表。协议商品、分组编号沿用首开命名规则推定。

use serde_json::{json, Map, Value};

use crate::act46side::{ORIGINAL, RERUN};

pub(super) const RERUN_SHOP: &str = "shop_act46sre";
pub(crate) const CURRENCIES: [(&str, &str, &str); 2] = [
    (ORIGINAL, "shop_act46side", "act46side_token_detector"),
    (RERUN, RERUN_SHOP, "act46side_token_detector_rep_1"),
];

const START: i64 = 1_795_291_200;
const END: i64 = 1_796_500_799;
const PROGRESS_ID: &str = "char_halo2_progress";

// 道具、道具类型、每次兑换数量、单价、库存。
type Offer = (&'static str, &'static str, i64, i64, i64);
const GROUPS: [&[Offer]; 4] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("30165", "MATERIAL", 1, 100, 1),
        ("30054", "MATERIAL", 1, 35, 3),
        ("31034", "MATERIAL", 1, 40, 3),
        ("31074", "MATERIAL", 1, 40, 3),
        ("furni_tradeLounge_carpet_01", "FURN", 1, 55, 1),
        ("furni_tradeLounge_projector_01", "FURN", 1, 65, 1),
        ("furni_tradeLounge_coffeeTable_01", "FURN", 1, 70, 1),
        ("furni_tradeLounge_wallpaper_01", "FURN", 1, 75, 1),
        ("furni_tradeLounge_floor_01", "FURN", 1, 75, 1),
    ],
    &[
        ("31063", "MATERIAL", 1, 12, 5),
        ("31103", "MATERIAL", 1, 12, 5),
        ("4001", "GOLD", 5000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        ("3303", "MATERIAL", 1, 4, 10),
        ("3302", "MATERIAL", 1, 2, 20),
    ],
    &[
        ("30022", "MATERIAL", 1, 3, 8),
        ("30042", "MATERIAL", 1, 3, 8),
        ("30062", "MATERIAL", 1, 4, 8),
        ("3271", "MATERIAL", 1, 6, 5),
    ],
    &[
        ("30103", "MATERIAL", 1, 40, -1),
        ("30093", "MATERIAL", 1, 35, -1),
        ("30083", "MATERIAL", 1, 30, -1),
        ("30073", "MATERIAL", 1, 25, -1),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

pub(super) fn rerun_catalog() -> Value {
    let mut next_good = 1;
    let groups: Vec<_> = GROUPS
        .into_iter()
        .enumerate()
        .map(|(index, offers)| {
            let group = index + 1;
            let mut goods = Vec::new();
            let mut progress = Map::new();
            if group == 1 {
                let tiers: Vec<_> = [250, 300, 350, 400, 450]
                    .into_iter()
                    .enumerate()
                    .map(|(index, price)| {
                        json!({
                            "order": index + 1,
                            "price": price,
                            "displayName": "溯光星源的信物",
                            "item": {"id": "p_char_1047_halo2", "type": "MATERIAL", "count": 1},
                        })
                    })
                    .collect();
                progress.insert(PROGRESS_ID.to_owned(), json!(tiers));
                goods.push(json!({
                    "goodId": format!("{RERUN}_1"),
                    "sortId": 1,
                    "goodType": "PROGRESS",
                    "progressGoodId": PROGRESS_ID,
                    "price": 0,
                    "availCount": 0,
                }));
                next_good += 1;
            }
            for &(id, kind, count, price, stock) in offers {
                goods.push(json!({
                    "goodId": format!("{RERUN}_{next_good}"),
                    "sortId": next_good,
                    "goodType": "NORMAL",
                    "item": {"id": id, "type": kind, "count": count},
                    "price": price,
                    "availCount": stock,
                }));
                next_good += 1;
            }
            json!({
                "shopGroupId": format!("{RERUN}_tag_{group}"),
                "sortId": group,
                "shopGood": goods,
                "progressGoods": progress,
            })
        })
        .collect();
    json!({
        "shopName": "观测站后勤处",
        "type": "SHOP_RARITY_GROUP",
        "price": {"id": CURRENCIES[1].2, "type": "ACTIVITY_ITEM", "count": 1},
        "iconColorCodes": "a42626",
        "buttonColorCodes": "a42626",
        "startTime": START,
        "endTime": END,
        "shopGroup": groups,
    })
}
