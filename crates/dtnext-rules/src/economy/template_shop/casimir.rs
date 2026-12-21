// 库存与定价取 PRTS「玛莉娅·临光」「玛莉娅临光2021」，缺少购买记录的编号按货单顺序补齐。

use dtnext_rules_core::activity::act13d5::{ORIGINAL, ORIGINAL_SHOP, RERUN, RERUN_TOKEN, TOKEN};
use serde_json::{json, Value};
use super::catalog::{furniture, material, shop_groups, Fields, Group, Offer, Token, PRICES_200};

const ORIGINAL_GROUPS: [&[Offer]; 3] = [
    &[
        ("char_277_sqrrel@ghost#1", "CHAR_SKIN", 1, 400, 1),
        ("7003", "TKT_GACHA", 1, 150, 3),
        material("30135", 100, 5),
        material("30044", 45, 10),
        material("31014", 35, 10),
        material("30014", 30, 10),
        furniture("furni_fNearl_wateringCan_01", 50),
        furniture("furni_fNearl_ceilingLight_01", 65),
        ("furni_fNearl_ceilingLight2_01", "FURN", 1, 35, 2),
        ("furni_fNearl_banner_01", "FURN", 1, 35, 2),
        furniture("furni_fNearl_branchDecor_01", 65),
        furniture("furni_fNearl_wallDecor_01", 90),
    ],
    &[
        material("30063", 15, 10),
        material("31023", 10, 15),
        ("4001", "GOLD", 5000, 7, 100),
        ("2004", "CARD_EXP", 2, 5, 25),
        ("2003", "CARD_EXP", 2, 3, 50),
        ("2002", "CARD_EXP", 2, 1, 120),
        material("3303", 4, 25),
        material("3302", 2, 50),
    ],
    &[
        material("30042", 4, 25),
        material("30022", 3, 25),
        material("30052", 4, 25),
        material("3221", 6, 4),
        ("3401", "MATERIAL", 10, 2, 200),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

const RERUN_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        material("30145", 100, 1),
        material("30064", 50, 3),
        material("30014", 40, 3),
        material("30044", 40, 3),
        furniture("furni_fNearl_wateringCan_01", 40),
        furniture("furni_fNearl_ceilingLight_01", 40),
        ("furni_fNearl_ceilingLight2_01", "FURN", 1, 30, 2),
        ("furni_fNearl_banner_01", "FURN", 1, 25, 2),
        furniture("furni_fNearl_branchDecor_01", 40),
        furniture("furni_fNearl_wallDecor_01", 60),
    ],
    &[
        material("30073", 8, 5),
        material("30023", 8, 5),
        ("4001", "GOLD", 5000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        material("3303", 4, 10),
        material("3302", 2, 20),
    ],
    &[
        material("30022", 2, 8),
        material("30032", 2, 8),
        material("30052", 3, 8),
        material("3221", 6, 4),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

pub(super) fn catalog(shop_id: &str) -> Value {
    let (activity, token, start, end, offers) = if shop_id == ORIGINAL_SHOP {
        (ORIGINAL, TOKEN, 1_602_748_800_i64, 1_604_519_999_i64, ORIGINAL_GROUPS)
    } else {
        (RERUN, RERUN_TOKEN, 1_633_075_200_i64, 1_634_241_599_i64, RERUN_GROUPS)
    };
    let mut groups = offers.map(Group::new);
    groups[0].tokens = &[Token {
        progress_id: "char_sophia_progress",
        item: "p_char_265_sophia",
        name: "鞭刃的信物",
        prices: PRICES_200,
    }];
    let shop_groups = shop_groups(activity, Some(start), &groups, Fields::Nullable);
    json!({
        "shopId": shop_id, "shopName": "免税纪念品店", "type": "SHOP_RARITY_GROUP",
        "price": {"id": token, "count": 1, "type": "ACTIVITY_ITEM"},
        "startTime": start, "endTime": end,
        "shopGroup": shop_groups, "allPriceDict": [], "accumulativePrizeGoods": {},
    })
}
