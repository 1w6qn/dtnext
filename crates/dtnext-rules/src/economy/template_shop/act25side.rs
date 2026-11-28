//! 2023 年首开与 2024 年复刻的专案联络处。价格和库存取 PRTS 的两期货单，
//! 商品编号按货单顺序排列，与官服存档的购买记录对齐。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::{RewardBundle, RuleError};

const ACTIVITY_TYPE: &str = "TYPE_ACT25SIDE";
const ORIGINAL: &str = "act25side";
const RERUN: &str = "act25sre";
const ORIGINAL_COIN: &str = "act25side_token_fdrchips";
const RERUN_COIN: &str = "act25side_token_fdrchips_rep_1";
pub(super) const ORIGINAL_SHOP: &str = "shop_act25side";
pub(super) const RERUN_SHOP: &str = "shop_act25sre";

const PROGRESS_ID: &str = "char_slent2_progress";
const POTENTIAL_ITEM: &str = "p_char_1031_slent2";
const POTENTIAL_PRICES: [i64; 5] = [250, 300, 350, 400, 450];

// 每次兑换的数量、单价和库存。库存 -1 表示不限购。
type Offer = (&'static str, &'static str, i64, i64, i64);
const ORIGINAL_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("mod_unlock_token", "MATERIAL", 1, 75, 3),
        ("30125", "MATERIAL", 1, 100, 5),
        ("30054", "MATERIAL", 1, 35, 10),
        ("30074", "MATERIAL", 1, 30, 10),
        ("31044", "MATERIAL", 1, 35, 10),
        ("31064", "MATERIAL", 1, 30, 10),
    ],
    &[
        ("mod_update_token_2", "MATERIAL", 1, 15, 10),
        ("mod_update_token_1", "MATERIAL", 1, 5, 60),
        ("30013", "MATERIAL", 1, 7, 15),
        ("30063", "MATERIAL", 1, 15, 15),
        ("30103", "MATERIAL", 1, 10, 15),
        ("31053", "MATERIAL", 1, 12, 15),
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
        ("3271", "MATERIAL", 1, 6, 5),
        ("3401", "MATERIAL", 10, 2, 200),
        ("4001", "GOLD", 20, 1, -1),
    ],
];
const RERUN_GROUPS: [&[Offer]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("30125", "MATERIAL", 1, 100, 1),
        ("30044", "MATERIAL", 1, 40, 3),
        ("30074", "MATERIAL", 1, 30, 3),
        ("31054", "MATERIAL", 1, 35, 3),
    ],
    &[
        ("30043", "MATERIAL", 1, 10, 5),
        ("31033", "MATERIAL", 1, 10, 5),
        ("4001", "GOLD", 5000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        ("3303", "MATERIAL", 1, 4, 10),
        ("3302", "MATERIAL", 1, 2, 20),
    ],
    &[
        ("30022", "MATERIAL", 1, 3, 8),
        ("30032", "MATERIAL", 1, 3, 8),
        ("30052", "MATERIAL", 1, 3, 8),
        ("3271", "MATERIAL", 1, 6, 5),
        ("4001", "GOLD", 20, 1, -1),
    ],
];
const FURNITURE: &[Offer] = &[
    ("furni_cultureroom_storage_01", "FURN", 1, 60, 1),
    ("furni_cultureroom_weatherstation_01", "FURN", 1, 60, 1),
    ("furni_cultureroom_documentshelf_01", "FURN", 1, 80, 1),
    ("furni_cultureroom_cultureshelf_01", "FURN", 1, 100, 1),
    ("furni_cultureroom_floorlamp_01", "FURN", 1, 100, 1),
    ("furni_cultureroom_longbench_01", "FURN", 1, 150, 1),
    ("furni_cultureroom_plant_01", "FURN", 1, 200, 1),
];

pub(super) fn add_fallbacks(shops: &mut Map<String, Value>) {
    for (shop, edition, coin, start, end, offers) in [
        (
            ORIGINAL_SHOP,
            ORIGINAL,
            ORIGINAL_COIN,
            1_682_913_600_i64,
            1_685_303_999_i64,
            ORIGINAL_GROUPS,
        ),
        (
            RERUN_SHOP,
            RERUN,
            RERUN_COIN,
            1_716_537_600_i64,
            1_717_703_999_i64,
            RERUN_GROUPS,
        ),
    ] {
        shops.entry(shop.to_owned()).or_insert_with(|| {
            super::normalize_shop(shop, &catalog(edition, coin, start, end, offers))
        });
    }
}

fn catalog(edition: &str, coin: &str, start: i64, end: i64, offers: [&[Offer]; 3]) -> Value {
    let tiers: Vec<_> = POTENTIAL_PRICES
        .into_iter()
        .enumerate()
        .map(|(index, price)| {
            json!({
                "order": index + 1,
                "price": price,
                "displayName": "淬羽赫默的信物",
                "item": {"id": POTENTIAL_ITEM, "type": "MATERIAL", "count": 1},
            })
        })
        .collect();
    let mut next_good = 1;
    let groups: Vec<_> = offers
        .into_iter()
        .enumerate()
        .map(|(index, offers)| {
            let mut goods = Vec::new();
            let mut progress = Map::new();
            if index == 0 {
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
            }
            let furniture = if index == 0 { FURNITURE } else { &[] };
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
            let group = index + 1;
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
        "shopName": "专案联络处",
        "type": "SHOP_RARITY_GROUP",
        "price": {"id": coin, "type": "ACTIVITY_ITEM", "count": 1},
        "startTime": start,
        "endTime": end,
        "shopGroup": groups,
    })
}

pub(super) fn coin_mirror(shop: &str) -> Option<[&'static str; 4]> {
    let edition = match shop {
        ORIGINAL_SHOP => ORIGINAL,
        RERUN_SHOP => RERUN,
        _ => return None,
    };
    Some(["activity", ACTIVITY_TYPE, edition, "actCoin"])
}

pub(crate) fn sync_currency(state: &mut PlayerState, edition: &str) -> Result<(), RuleError> {
    match edition {
        ORIGINAL => credit_currency(state, ORIGINAL_SHOP, 0),
        RERUN => credit_currency(state, RERUN_SHOP, 0),
        _ => Ok(()),
    }
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let shop = match reward.id.as_str() {
        ORIGINAL_COIN => ORIGINAL_SHOP,
        RERUN_COIN => RERUN_SHOP,
        _ => return Ok(false),
    };
    credit_currency(state, shop, reward.count)?;
    Ok(true)
}

fn credit_currency(state: &mut PlayerState, shop: &str, count: i64) -> Result<(), RuleError> {
    let mirror = coin_mirror(shop).expect("孤星商店活动币路径");
    let balance = state
        .get_i64(&[super::ROOT, shop, "coin"])
        .or_else(|| state.get_i64(&mirror))
        .unwrap_or_default()
        .max(0)
        .checked_add(count)
        .ok_or_else(|| RuleError::internal("孤星商店余额溢出"))?;
    if !state.contains(&[super::ROOT, shop]) {
        state.set_value(
            &[super::ROOT, shop],
            json!({"info": [], "progressInfo": {}}),
        )?;
    }
    state.set_i64(&[super::ROOT, shop, "coin"], balance)?;
    state.set_i64(&mirror, balance)?;
    Ok(())
}

/// 复刻商店与指令目录使用相同的家具持有上限和情报凭证档位。
pub(crate) fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> Result<Vec<RewardBundle>, RuleError> {
    let Some((limit, value)) = furniture_exchange(package, &reward.id) else {
        return Ok(vec![reward.clone()]);
    };
    let owned = state
        .get_i64(&["building", "furniture", &reward.id, "count"])
        .unwrap_or_default()
        .max(0);
    let retained = reward.count.min(limit.saturating_sub(owned).max(0));
    let intel = value
        .checked_mul(reward.count - retained)
        .ok_or_else(|| RuleError::internal("孤星复刻家具兑换数量溢出"))?;
    Ok([
        RewardBundle::new(&reward.id, retained, "FURN"),
        RewardBundle::new("REP_COIN", intel, "REP_COIN"),
    ]
    .into_iter()
    .filter(|reward| reward.count > 0)
    .collect())
}

fn furniture_exchange(package: &Package, id: &str) -> Option<(i64, i64)> {
    let rows = package
        .record("replicate_table", "Replications", RERUN)?
        .list("ReplicateList")?;
    (0..rows.len()).find_map(|index| {
        let row = rows.table(index)?;
        let item = row.table("Item")?;
        let currency = row.table("ReplicateTokenItem")?;
        if item.str("Id") != Some(id) || currency.str("Id") != Some("REP_COIN") {
            return None;
        }
        let limit = item.i64("Count").filter(|count| *count > 0)?;
        let value = currency.i64("Count").filter(|count| *count > 0)?;
        Some((limit, value))
    })
}
