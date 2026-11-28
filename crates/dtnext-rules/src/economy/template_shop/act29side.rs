//! 2023 年秋月演奏会货单，分组、价格和库存来自 PRTS「崔林特尔梅之金」。
//! 商品编号按货单顺序补齐，并与历史存档中的 `act29side_*` 购买记录对照。

use serde_json::{json, Value};

pub(super) const ORIGINAL_SHOP: &str = "shop_act29side";
pub(super) const RERUN_SHOP: &str = "shop_act29sre";

const START: i64 = 1_698_811_200;
const END: i64 = 1_701_201_599;

// 物品 ID、类型、每次获得数量、单价、库存。库存 -1 表示不限购。
type Good = (&'static str, &'static str, i64, i64, i64);

const GROUPS: [&[Good]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("mod_unlock_token", "MATERIAL", 1, 75, 3),
        ("30115", "MATERIAL", 1, 100, 5),
        ("30155", "MATERIAL", 1, 100, 5),
        ("30014", "MATERIAL", 1, 25, 10),
        ("30044", "MATERIAL", 1, 40, 10),
        ("30094", "MATERIAL", 1, 35, 10),
        ("31014", "MATERIAL", 1, 30, 10),
        ("31054", "MATERIAL", 1, 35, 10),
        ("31064", "MATERIAL", 1, 30, 10),
        ("furni_magicAcademy_cabinet_01", "FURN", 1, 110, 1),
        ("furni_magicAcademy_stair_01", "FURN", 1, 90, 1),
        ("furni_magicAcademy_wallpaper_01", "FURN", 1, 90, 1),
        ("furni_magicAcademy_floor_01", "FURN", 1, 90, 1),
    ],
    &[
        ("mod_update_token_2", "MATERIAL", 1, 15, 10),
        ("mod_update_token_1", "MATERIAL", 1, 5, 60),
        ("30033", "MATERIAL", 1, 8, 15),
        ("30083", "MATERIAL", 1, 10, 15),
        ("31013", "MATERIAL", 1, 12, 15),
        ("31033", "MATERIAL", 1, 10, 15),
        ("4001", "GOLD", 5_000, 7, 120),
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
        ("3221", "MATERIAL", 1, 6, 5),
        ("3401", "MATERIAL", 10, 2, 200),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

pub(super) fn original_catalog() -> Value {
    let activity = crate::act29side::ORIGINAL;
    let mut sort = 0;
    let groups: Vec<_> = GROUPS
        .into_iter()
        .enumerate()
        .map(|(index, goods)| {
            let number = index + 1;
            let goods: Vec<_> = goods
                .iter()
                .map(|&(id, item_type, count, price, stock)| {
                    sort += 1;
                    json!({
                        "goodId": format!("{activity}_{sort}"), "displayName": null,
                        "sortId": sort, "goodType": "NORMAL", "progressGoodId": null,
                        "item": {"id": id, "type": item_type, "count": count},
                        "price": price, "availCount": stock,
                    })
                })
                .collect();
            json!({
                "shopGroupId": format!("{activity}_tag_{number}"), "sortId": number,
                "preGroup": null, "startTime": START, "lockDesc": null,
                "shopGood": goods,
            })
        })
        .collect();
    super::normalize_shop(
        ORIGINAL_SHOP,
        &json!({
            "shopId": ORIGINAL_SHOP, "shopName": "秋月演奏会", "type": "SHOP_RARITY_GROUP",
            "price": {"id": "act29side_token_erin", "count": 1, "type": "ACTIVITY_ITEM"},
            "iconColorCodes": "313131", "buttonColorCodes": "9b816d",
            "startTime": START, "endTime": END, "shopGroup": groups,
        }),
    )
}
