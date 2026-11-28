//! 苦鳞酒馆的历史目录。单价、库存和分组见 PRTS 的「愚人号」「愚人号2023」商店表。
//! 商品 id 顺序与历史官服同步档的购买记录对照，阶梯键为 char_lumen_progress。

use serde_json::{json, Map, Value};

pub(super) use crate::act17side::{ORIGINAL_SHOP as ORIGINAL, REISSUE_SHOP as REISSUE};
const PROGRESS_ID: &str = "char_lumen_progress";

// 物品 ID、类型、每次获得数量、单价、库存。库存 -1 表示不限购。
type Offer = (&'static str, &'static str, i64, i64, i64);

const FURNITURE: &[Offer] = &[
    ("furni_goldBoat_wallpaper_01", "FURN", 1, 70, 1),
    ("furni_goldBoat_floor_01", "FURN", 1, 70, 1),
    ("furni_goldBoat_chair_01", "FURN", 1, 60, 1),
    ("furni_goldBoat_carpet_L_01", "FURN", 1, 50, 1),
    ("furni_goldBoat_carpet_S_01", "FURN", 1, 20, 1),
    ("furni_goldBoat_ceilingDeco_S_01", "FURN", 1, 40, 2),
    ("furni_goldBoat_ceilingLight_S_01", "FURN", 1, 30, 2),
];

const ORIGINAL_GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    ("mod_unlock_token", "MATERIAL", 1, 75, 3),
    ("30145", "MATERIAL", 1, 100, 5),
    ("30094", "MATERIAL", 1, 35, 10),
    ("30104", "MATERIAL", 1, 35, 10),
    ("31014", "MATERIAL", 1, 30, 10),
    ("30014", "MATERIAL", 1, 25, 10),
];

const ORIGINAL_PURPLE: &[Offer] = &[
    ("31043", "MATERIAL", 1, 12, 15),
    ("31033", "MATERIAL", 1, 10, 15),
    ("30053", "MATERIAL", 1, 10, 15),
    ("30073", "MATERIAL", 1, 8, 15),
    ("4001", "GOLD", 5_000, 7, 120),
    ("2004", "CARD_EXP", 2, 5, 30),
    ("2003", "CARD_EXP", 2, 3, 50),
    ("2002", "CARD_EXP", 2, 1, 150),
    ("3303", "MATERIAL", 1, 4, 25),
    ("3302", "MATERIAL", 1, 2, 50),
];

const ORIGINAL_GRAY: &[Offer] = &[
    ("30012", "MATERIAL", 1, 2, 40),
    ("30022", "MATERIAL", 1, 3, 30),
    ("30032", "MATERIAL", 1, 3, 30),
    ("30042", "MATERIAL", 1, 3, 25),
    ("30052", "MATERIAL", 1, 3, 25),
    ("30062", "MATERIAL", 1, 4, 20),
    ("3261", "MATERIAL", 1, 6, 5),
    ("3401", "MATERIAL", 10, 2, 200),
    ("4001", "GOLD", 20, 1, -1),
];

const REISSUE_GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    ("30115", "MATERIAL", 1, 100, 1),
    ("30084", "MATERIAL", 1, 35, 3),
    ("30044", "MATERIAL", 1, 40, 3),
    ("30014", "MATERIAL", 1, 70, 3),
];

const REISSUE_PURPLE: &[Offer] = &[
    ("30093", "MATERIAL", 1, 12, 5),
    ("31013", "MATERIAL", 1, 12, 5),
    ("4001", "GOLD", 5_000, 7, 20),
    ("2004", "CARD_EXP", 2, 5, 5),
    ("2003", "CARD_EXP", 2, 3, 10),
    ("2002", "CARD_EXP", 2, 1, 20),
    ("3303", "MATERIAL", 1, 4, 10),
    ("3302", "MATERIAL", 1, 2, 20),
];

const REISSUE_GRAY: &[Offer] = &[
    ("30012", "MATERIAL", 1, 2, 8),
    ("30022", "MATERIAL", 1, 3, 8),
    ("30052", "MATERIAL", 1, 3, 8),
    ("3261", "MATERIAL", 1, 6, 5),
    ("4001", "GOLD", 20, 1, -1),
];

pub(super) fn add_fallbacks(shops: &mut Map<String, Value>) {
    const ENTRIES: [(&str, &str, i64, i64, [&[Offer]; 3]); 2] = [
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
    ];
    for (id, token, start, end, offers) in ENTRIES {
        if !shops.contains_key(id) {
            let shop = catalog(id, token, start, end, offers);
            shops.insert(id.to_owned(), super::normalize_shop(id, &shop));
        }
    }
}

fn catalog(id: &str, token: &str, start: i64, end: i64, offers: [&[Offer]; 3]) -> Value {
    let activity = id.trim_start_matches("shop_");
    let mut good_index = 1;
    let groups: Vec<_> = offers
        .into_iter()
        .enumerate()
        .map(|(index, offers)| {
            let mut goods = Vec::new();
            let mut progress = Map::new();
            if index == 0 {
                let tiers: Vec<_> = [250, 300, 350, 400, 450]
                    .into_iter()
                    .enumerate()
                    .map(|(index, price)| {
                        json!({
                            "order": index + 1,
                            "price": price,
                            "displayName": "流明的信物",
                            "item": {"id": "p_char_4042_lumen", "type": "MATERIAL", "count": 1},
                        })
                    })
                    .collect();
                progress.insert(PROGRESS_ID.to_owned(), Value::Array(tiers));
                goods.push(json!({
                    "goodId": format!("{activity}_1"),
                    "sortId": 1,
                    "goodType": "PROGRESS",
                    "progressGoodId": PROGRESS_ID,
                    "price": 0,
                    "availCount": 0,
                }));
                good_index += 1;
            }

            let extra = if index == 0 { FURNITURE } else { &[] };
            for &(item, ty, count, price, avail) in offers.iter().chain(extra) {
                goods.push(json!({
                    "goodId": format!("{activity}_{good_index}"),
                    "sortId": good_index,
                    "goodType": "NORMAL",
                    "item": {"id": item, "type": ty, "count": count},
                    "price": price,
                    "availCount": avail,
                }));
                good_index += 1;
            }

            let stage = index + 1;
            json!({
                "shopGroupId": format!("{activity}_tag_{stage}"),
                "sortId": stage,
                "startTime": start,
                "shopGood": goods,
                "progressGoods": progress,
            })
        })
        .collect();
    json!({
        "shopId": id,
        "shopName": "苦鳞酒馆",
        "type": "SHOP_RARITY_GROUP",
        "price": {"id": token, "type": "ACTIVITY_ITEM", "count": 1},
        "startTime": start,
        "endTime": end,
        "shopGroup": groups,
    })
}
