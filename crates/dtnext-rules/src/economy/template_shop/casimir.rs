//! 2020 年原版和 2021 年复刻的免税纪念品店。
//!
//! 商品分组、库存和价格见 PRTS 的「玛莉娅·临光」和「玛莉娅临光2021」。
//! 商品编号沿用样本存档中的活动前缀和序号，未留下购买记录的编号按商品顺序补齐。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::RewardBundle;

pub(super) const ORIGINAL_SHOP: &str = "shop_act13d5";
pub(super) const RERUN_SHOP: &str = "shop_act7sre";

const PROGRESS_ID: &str = "char_sophia_progress";
const POTENTIAL_ITEM: &str = "p_char_265_sophia";
const POTENTIAL_PRICES: [i64; 5] = [200, 240, 280, 320, 360];

// 每次兑换的数量、单价和库存。库存 -1 表示不限购。
type Good = (&'static str, &'static str, i64, i64, i64);

const ORIGINAL_GROUPS: [&[Good]; 3] = [
    &[
        ("char_277_sqrrel@ghost#1", "CHAR_SKIN", 1, 400, 1),
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("30135", "MATERIAL", 1, 100, 5),
        ("30044", "MATERIAL", 1, 45, 10),
        ("31014", "MATERIAL", 1, 35, 10),
        ("30014", "MATERIAL", 1, 30, 10),
        ("furni_fNearl_wateringCan_01", "FURN", 1, 50, 1),
        ("furni_fNearl_ceilingLight_01", "FURN", 1, 65, 1),
        ("furni_fNearl_ceilingLight2_01", "FURN", 1, 35, 2),
        ("furni_fNearl_banner_01", "FURN", 1, 35, 2),
        ("furni_fNearl_branchDecor_01", "FURN", 1, 65, 1),
        ("furni_fNearl_wallDecor_01", "FURN", 1, 90, 1),
    ],
    &[
        ("30063", "MATERIAL", 1, 15, 10),
        ("31023", "MATERIAL", 1, 10, 15),
        ("4001", "GOLD", 5000, 7, 100),
        ("2004", "CARD_EXP", 2, 5, 25),
        ("2003", "CARD_EXP", 2, 3, 50),
        ("2002", "CARD_EXP", 2, 1, 120),
        ("3303", "MATERIAL", 1, 4, 25),
        ("3302", "MATERIAL", 1, 2, 50),
    ],
    &[
        ("30042", "MATERIAL", 1, 4, 25),
        ("30022", "MATERIAL", 1, 3, 25),
        ("30052", "MATERIAL", 1, 4, 25),
        ("3221", "MATERIAL", 1, 6, 4),
        ("3401", "MATERIAL", 10, 2, 200),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

const RERUN_GROUPS: [&[Good]; 3] = [
    &[
        ("7003", "TKT_GACHA", 1, 150, 3),
        ("30145", "MATERIAL", 1, 100, 1),
        ("30064", "MATERIAL", 1, 50, 3),
        ("30014", "MATERIAL", 1, 40, 3),
        ("30044", "MATERIAL", 1, 40, 3),
        ("furni_fNearl_wateringCan_01", "FURN", 1, 40, 1),
        ("furni_fNearl_ceilingLight_01", "FURN", 1, 40, 1),
        ("furni_fNearl_ceilingLight2_01", "FURN", 1, 30, 2),
        ("furni_fNearl_banner_01", "FURN", 1, 25, 2),
        ("furni_fNearl_branchDecor_01", "FURN", 1, 40, 1),
        ("furni_fNearl_wallDecor_01", "FURN", 1, 60, 1),
    ],
    &[
        ("30073", "MATERIAL", 1, 8, 5),
        ("30023", "MATERIAL", 1, 8, 5),
        ("4001", "GOLD", 5000, 7, 20),
        ("2004", "CARD_EXP", 2, 5, 5),
        ("2003", "CARD_EXP", 2, 3, 10),
        ("2002", "CARD_EXP", 2, 1, 20),
        ("3303", "MATERIAL", 1, 4, 10),
        ("3302", "MATERIAL", 1, 2, 20),
    ],
    &[
        ("30022", "MATERIAL", 1, 2, 8),
        ("30032", "MATERIAL", 1, 2, 8),
        ("30052", "MATERIAL", 1, 3, 8),
        ("3221", "MATERIAL", 1, 6, 4),
        ("4001", "GOLD", 20, 1, -1),
    ],
];

pub(super) fn catalog(shop_id: &str) -> Value {
    let (activity, token, start, end, groups) = if shop_id == ORIGINAL_SHOP {
        (
            "act13d5",
            "act13d5_token_securities",
            1_602_748_800_i64,
            1_604_519_999_i64,
            ORIGINAL_GROUPS,
        )
    } else {
        (
            "act7sre",
            "act13d5_token_securities_rep_1",
            1_633_075_200_i64,
            1_634_241_599_i64,
            RERUN_GROUPS,
        )
    };
    let mut shop_groups = Map::new();
    let mut number = 1;
    for (group_index, products) in groups.into_iter().enumerate() {
        let group_number = group_index + 1;
        let group_id = format!("{activity}_tag_{group_number}");
        let mut goods = Map::new();
        let mut progress = Map::new();
        if group_number == 1 {
            let good_id = format!("{activity}_{number}");
            goods.insert(
                good_id.clone(),
                json!({
                    "goodId": good_id, "displayName": null, "sortId": number,
                    "goodType": "PROGRESS", "item": null, "progressGoodId": PROGRESS_ID,
                    "price": 0, "availCount": 0,
                }),
            );
            number += 1;
            let tiers: Vec<_> = POTENTIAL_PRICES
                .into_iter()
                .enumerate()
                .map(|(index, price)| {
                    json!({
                        "order": index + 1, "price": price, "displayName": "鞭刃的信物",
                        "item": {"id": POTENTIAL_ITEM, "type": "MATERIAL", "count": 1},
                    })
                })
                .collect();
            progress.insert(PROGRESS_ID.to_string(), Value::Array(tiers));
        }
        for &(id, item_type, count, price, stock) in products {
            let good_id = format!("{activity}_{number}");
            goods.insert(
                good_id.clone(),
                json!({
                    "goodId": good_id, "displayName": null, "sortId": number,
                    "goodType": "NORMAL", "progressGoodId": null,
                    "item": {"id": id, "type": item_type, "count": count},
                    "price": price, "availCount": stock,
                }),
            );
            number += 1;
        }
        shop_groups.insert(
            group_id.clone(),
            json!({
                "shopGroupId": group_id, "sortId": group_number, "preGroup": null,
                "startTime": start, "lockDesc": null, "shopGood": goods, "progressGoods": progress,
            }),
        );
    }
    json!({
        "shopId": shop_id, "shopName": "免税纪念品店", "type": "SHOP_RARITY_GROUP",
        "price": {"id": token, "count": 1, "type": "ACTIVITY_ITEM"},
        "startTime": start, "endTime": end,
        "shopGroup": shop_groups, "allPriceDict": [], "accumulativePrizeGoods": {},
    })
}

/// 复刻的多件限定奖励逐件检查持有上限，超出的数量换成情报凭证。
pub(crate) fn rerun_rewards(
    package: &Package,
    state: &mut PlayerState,
    mut reward: RewardBundle,
) -> Vec<RewardBundle> {
    let owned = match reward.item_type.as_str() {
        "FURN" => state.get_i64(&["building", "furniture", &reward.id, "count"]),
        "CHAR_SKIN" => state.get_i64(&["skin", "characterSkins", &reward.id]),
        _ => return vec![reward],
    }
    .unwrap_or_default()
    .max(0);
    let Some(entries) = package
        .record("replicate_table", "Replications", "act7sre")
        .and_then(|row| row.list("ReplicateList"))
    else {
        return vec![reward];
    };
    let exchange = (0..entries.len()).find_map(|index| {
        let row = entries.table(index)?;
        let item = row.table("Item")?;
        if item.str("Id") != Some(reward.id.as_str()) {
            return None;
        }
        let currency = row.table("ReplicateTokenItem")?;
        if currency.str("Id") != Some("REP_COIN") {
            return None;
        }
        let limit = item.i64("Count").filter(|count| *count > 0)?;
        let unit_value = currency.i64("Count").filter(|count| *count > 0)?;
        Some((limit, unit_value))
    });
    let Some((limit, unit_value)) = exchange else {
        return vec![reward];
    };
    let retained = reward.count.min(limit.saturating_sub(owned).max(0));
    let Some(intel) = (reward.count - retained)
        .checked_mul(unit_value)
        .filter(|value| *value > 0)
    else {
        return vec![reward];
    };
    let mut rewards = Vec::new();
    reward.count = retained;
    if retained > 0 {
        rewards.push(reward);
    }
    rewards.push(RewardBundle::new("REP_COIN", intel, "REP_COIN"));
    rewards
}
