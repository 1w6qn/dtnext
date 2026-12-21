// 价格、库存与分组取 PRTS「崔林特尔梅之金」秋月演奏会，编号按货单顺序补齐。

use super::catalog::{furniture, material, shop_groups, Fields, Group, Offer};
use serde_json::{json, Value};

pub(super) const ORIGINAL_SHOP: &str = "shop_act29side";
pub(super) const RERUN_SHOP: &str = "shop_act29sre";

const START: i64 = 1_698_811_200;
const END: i64 = 1_701_201_599;


const GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        material("mod_unlock_token", 75, 3),
        material("30115", 100, 5),
        material("30155", 100, 5),
        material("30014", 25, 10),
        material("30044", 40, 10),
        material("30094", 35, 10),
        material("31014", 30, 10),
        material("31054", 35, 10),
        material("31064", 30, 10),
        furniture("furni_magicAcademy_cabinet_01", 110),
        furniture("furni_magicAcademy_stair_01", 90),
        furniture("furni_magicAcademy_wallpaper_01", 90),
        furniture("furni_magicAcademy_floor_01", 90),
    ],
    &[
        material("mod_update_token_2", 15, 10),
        material("mod_update_token_1", 5, 60),
        material("30033", 8, 15),
        material("30083", 10, 15),
        material("31013", 12, 15),
        material("31033", 10, 15),
        ("4001", "GOLD", 5_000, 7, 120),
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
        material("3221", 6, 5),
        ("3401", "MATERIAL", 10, 2, 200),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

pub(super) fn original_catalog() -> Value {
    let activity = crate::act29side::ORIGINAL;
    let groups = shop_groups(activity, Some(START), &GROUPS.map(Group::new), Fields::Nullable);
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
