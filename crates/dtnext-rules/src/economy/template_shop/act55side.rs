use serde_json::{Map, Value, json};

use crate::act55side::{COIN, ID, SHOP};

const START: i64 = 1_793_487_600;
const REWARD_END: i64 = 1_795_895_999;
const TOKEN_PROGRESS: &str = "char_dminon_progress";
const TOKEN_PRICES: [i64; 5] = [250, 300, 350, 400, 450];

// 「炮火所掩埋的」首开库存与价格见 PRTS，商品键沿用同类模板商店编号。
// 每行依次为物品 ID、类型、单份数量、单价及库存，-1 为不限购。
type Offer = (&'static str, &'static str, i64, i64, i64);
const RETRO: &[Offer] = &[
    ("char_151_myrtle@epoque#12", "CHAR_SKIN", 1, 500, 1),
    ("char_492_quercu@epoque#17", "CHAR_SKIN", 1, 500, 1),
];
const GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    ("mod_unlock_token", "MATERIAL", 1, 75, 3),
    ("30155", "MATERIAL", 1, 100, 5),
    ("31024", "MATERIAL", 1, 35, 10),
    ("31054", "MATERIAL", 1, 35, 10),
    ("31084", "MATERIAL", 1, 45, 10),
    ("31104", "MATERIAL", 1, 35, 10),
    ("furni_tsarPalace_plant_01", "FURN", 1, 55, 1),
    ("furni_tsarPalace_mirror_01", "FURN", 1, 55, 1),
    ("furni_tsarPalace_shelf_02", "FURN", 1, 60, 1),
    ("furni_tsarPalace_plant_02", "FURN", 1, 60, 1),
    ("furni_tsarPalace_recordplayer_01", "FURN", 1, 50, 1),
];
const PURPLE: &[Offer] = &[
    ("mod_update_token_2", "MATERIAL", 1, 15, 10),
    ("mod_update_token_1", "MATERIAL", 1, 5, 60),
    ("30013", "MATERIAL", 1, 7, 15),
    ("30043", "MATERIAL", 1, 10, 15),
    ("31043", "MATERIAL", 1, 12, 15),
    ("31073", "MATERIAL", 1, 12, 15),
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
    ("3281", "MATERIAL", 1, 6, 5),
    ("3401", "MATERIAL", 10, 2, 200),
];
const UNLIMITED: &[Offer] = &[
    ("30103", "MATERIAL", 1, 40, -1),
    ("30093", "MATERIAL", 1, 35, -1),
    ("30083", "MATERIAL", 1, 30, -1),
    ("30073", "MATERIAL", 1, 25, -1),
    ("4001", "GOLD", 20, 1, -1),
];

pub(super) fn catalog() -> Value {
    let mut groups = Vec::new();
    let mut next_good = 1;
    for (index, offers) in [RETRO, GOLD, PURPLE, GRAY, UNLIMITED]
        .into_iter()
        .enumerate()
    {
        let group = index + 1;
        let mut goods = Vec::new();
        let mut progress = Map::new();
        if group == 2 {
            let tiers: Vec<_> = TOKEN_PRICES
                .into_iter()
                .enumerate()
                .map(|(index, price)| {
                    json!({
                        "order": index + 1,
                        "price": price,
                        "displayName": "国度的信物",
                        "item": {"id": "p_char_4246_dminon", "type": "MATERIAL", "count": 1},
                    })
                })
                .collect();
            progress.insert(TOKEN_PROGRESS.to_owned(), json!(tiers));
            goods.push(json!({
                "goodId": format!("{ID}_{next_good}"),
                "sortId": next_good,
                "goodType": "PROGRESS",
                "progressGoodId": TOKEN_PROGRESS,
                "price": 0,
                "availCount": 0,
            }));
            next_good += 1;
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
        groups.push(json!({
            "shopGroupId": format!("{ID}_tag_{group}"),
            "sortId": group,
            "startTime": START,
            "shopGood": goods,
            "progressGoods": progress,
        }));
    }
    super::normalize_shop(
        SHOP,
        &json!({
            "shopName": "炮火所掩埋的",
            "type": "SHOP_RARITY_GROUP",
            "price": {"id": COIN, "type": "ACTIVITY_ITEM", "count": 1},
            "startTime": START,
            "endTime": REWARD_END,
            "shopGroup": groups,
        }),
    )
}
