use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::RewardBundle;
use crate::RuleError;

pub(super) const ORIGINAL: &str = "shop_act13side";
const RERUN: &str = "shop_act13sre";
const PROGRESS_ID: &str = "char_wildmn_progress";

// PRTS 两期商业展销，物品 ID 与类型取内容包。兑换数量与单价按原始货架区分。
// 原版存档 act13side_11 至 _15 与最后五件家具的持有情况相符，沿用该商品编号顺序。
struct Good {
    item: &'static str,
    kind: &'static str,
    amount: i64,
    stock: i64,
    price: i64,
}

const fn material(item: &'static str, stock: i64, price: i64) -> Good {
    Good {
        item,
        kind: "MATERIAL",
        amount: 1,
        stock,
        price,
    }
}

const fn furniture(item: &'static str, price: i64) -> Good {
    Good {
        item,
        kind: "FURN",
        amount: 1,
        stock: 1,
        price,
    }
}

const fn gold(amount: i64, stock: i64, price: i64) -> Good {
    Good {
        item: "4001",
        kind: "GOLD",
        amount,
        stock,
        price,
    }
}

const fn exp(item: &'static str, stock: i64, price: i64) -> Good {
    Good {
        item,
        kind: "CARD_EXP",
        amount: 2,
        stock,
        price,
    }
}

const TICKET: Good = Good {
    item: "7003",
    kind: "TKT_GACHA",
    amount: 1,
    stock: 3,
    price: 150,
};
const FURNITURE: &[Good] = &[
    furniture("furni_kazimierz_downlight_01", 75),
    furniture("furni_kazimierz_chair2_R_01", 75),
    furniture("furni_kazimierz_chair_R_01", 90),
    furniture("furni_kazimierz_partition_01", 160),
    furniture("furni_kazimierz_wallpaper_01", 85),
    furniture("furni_kazimierz_floor_01", 85),
    furniture("furni_kazimierz_LED_F_01", 100),
];
const ORIGINAL_GOLD: &[Good] = &[
    TICKET,
    material("mod_unlock_token", 2, 75),
    material("30125", 5, 100),
    material("30044", 10, 45),
    material("30104", 10, 40),
    material("30084", 10, 40),
    material("30014", 10, 30),
];
const ORIGINAL_PURPLE: &[Good] = &[
    material("30053", 15, 13),
    material("31053", 15, 12),
    material("31013", 15, 12),
    material("30103", 15, 15),
    gold(5000, 120, 7),
    exp("2004", 30, 5),
    exp("2003", 50, 3),
    exp("2002", 150, 1),
    material("3303", 25, 4),
    material("3302", 50, 2),
];
const ORIGINAL_GREY: &[Good] = &[
    material("30012", 40, 3),
    material("30022", 30, 4),
    material("30032", 30, 4),
    material("30042", 25, 5),
    material("30052", 25, 5),
    material("30062", 20, 6),
    material("3211", 4, 6),
    Good {
        item: "3401",
        kind: "MATERIAL",
        amount: 10,
        stock: 200,
        price: 2,
    },
    gold(20, -1, 1),
];
const RERUN_GOLD: &[Good] = &[
    TICKET,
    material("30145", 1, 100),
    material("31024", 3, 35),
    material("30084", 3, 35),
    material("30014", 3, 25),
];
const RERUN_PURPLE: &[Good] = &[
    material("30043", 5, 10),
    material("31023", 5, 10),
    gold(5000, 20, 7),
    exp("2004", 5, 5),
    exp("2003", 10, 3),
    exp("2002", 20, 1),
    material("3303", 10, 4),
    material("3302", 20, 2),
];
const RERUN_GREY: &[Good] = &[
    material("30052", 8, 3),
    material("30042", 8, 3),
    material("30012", 8, 2),
    material("3211", 5, 6),
    gold(20, -1, 1),
];

pub(super) fn builtin_shops() -> Map<String, Value> {
    let original = catalog(
        ORIGINAL,
        "act13side",
        "act13side_token_model",
        1_635_739_200,
        1_638_129_599,
        [ORIGINAL_GOLD, ORIGINAL_PURPLE, ORIGINAL_GREY],
    );
    let rerun = catalog(
        RERUN,
        "act13sre",
        "act13side_token_model_rep_1",
        1_663_833_600,
        1_664_999_999,
        [RERUN_GOLD, RERUN_PURPLE, RERUN_GREY],
    );
    [(ORIGINAL.to_owned(), original), (RERUN.to_owned(), rerun)]
        .into_iter()
        .collect()
}

fn catalog(
    shop_id: &str,
    prefix: &str,
    currency: &str,
    start: i64,
    end: i64,
    rows: [&[Good]; 3],
) -> Value {
    let mut groups = Map::new();
    let mut position = 1;
    for (index, tier) in rows.into_iter().enumerate() {
        let number = index + 1;
        let group_id = format!("{prefix}_tag_{number}");
        let mut goods = Map::new();
        let mut tiers = Map::new();
        let extra_goods = if number == 1 {
            let id = format!("{prefix}_{position}");
            goods.insert(
                id.clone(),
                json!({
                    "goodId": id, "sortId": position, "goodType": "PROGRESS",
                    "progressGoodId": PROGRESS_ID, "price": 0, "availCount": 0,
                }),
            );
            position += 1;
            let stages: Vec<_> = [200, 240, 280, 320, 360]
                .into_iter()
                .enumerate()
                .map(|(index, price)| {
                    json!({"order": index + 1, "price": price, "displayName": "野鬃的信物",
                    "item": {"id": "p_char_496_wildmn", "type": "MATERIAL", "count": 1}})
                })
                .collect();
            tiers.insert(PROGRESS_ID.to_owned(), json!(stages));
            FURNITURE
        } else {
            &[]
        };
        for good in tier.iter().chain(extra_goods) {
            let id = format!("{prefix}_{position}");
            goods.insert(
                id.clone(),
                json!({
                    "goodId": id, "sortId": position, "goodType": "NORMAL",
                    "item": {"id": good.item, "type": good.kind, "count": good.amount},
                    "price": good.price, "availCount": good.stock,
                }),
            );
            position += 1;
        }
        groups.insert(group_id.clone(), json!({
            "shopGroupId": group_id, "sortId": number, "shopGood": goods, "progressGoods": tiers,
        }));
    }
    super::normalize_shop(
        shop_id,
        &json!({
            "shopId": shop_id, "shopName": "商业展销", "type": "SHOP_RARITY_GROUP",
            "price": {"id": currency, "type": "ACTIVITY_ITEM", "count": 1},
            "startTime": start, "endTime": end, "shopGroup": groups,
        }),
    )
}

pub(super) fn convert_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    shop_id: &str,
    original_shop: Option<&Value>,
    rewards: &mut Vec<RewardBundle>,
) -> Result<(), RuleError> {
    if shop_id != RERUN {
        return Ok(());
    }
    let Some(package) = package else {
        return Ok(());
    };
    let Some(entries) = package
        .record("replicate_table", "Replications", "act13sre")
        .and_then(|row| row.list("ReplicateList"))
    else {
        return Ok(());
    };
    let mut converted = Vec::new();
    for reward in rewards
        .iter_mut()
        .filter(|reward| reward.item_type == "FURN")
    {
        let Some(row) = (0..entries.len())
            .filter_map(|index| entries.table(index))
            .find(|row| {
                row.table("Item").and_then(|item| item.str("Id")) == Some(reward.id.as_str())
            })
        else {
            continue;
        };
        let cap = row
            .table("Item")
            .and_then(|item| item.i64("Count"))
            .unwrap_or(0);
        if cap <= 0 {
            continue;
        }
        let owned = state
            .get_i64(&["building", "furniture", &reward.id, "count"])
            .unwrap_or(0);
        let purchased = original_purchases(state, original_shop, &reward.id);
        let available = cap.saturating_sub(owned.max(purchased)).max(0);
        let to_convert = reward.count.saturating_sub(available).max(0);
        if to_convert == 0 {
            continue;
        }
        let replacement = row
            .table("ReplicateTokenItem")
            .map(|item| RewardBundle::from_record(package, item))
            .filter(|item| item.id == "REP_COIN" && item.item_type == "REP_COIN" && item.count > 0)
            .ok_or_else(|| RuleError::internal("长夜临光家具的情报凭证配置无效"))?;
        let amount = replacement
            .count
            .checked_mul(to_convert)
            .ok_or_else(|| RuleError::internal("长夜临光家具的情报凭证数量溢出"))?;
        reward.count -= to_convert;
        converted.push(RewardBundle::new(
            replacement.id,
            amount,
            replacement.item_type,
        ));
    }
    rewards.retain(|reward| reward.count > 0);
    rewards.extend(converted);
    Ok(())
}

fn original_purchases(state: &mut PlayerState, shop: Option<&Value>, item_id: &str) -> i64 {
    let Some(entry) = state.get(&[super::ROOT, ORIGINAL]) else {
        return 0;
    };
    let Some(entry) = entry.as_object() else {
        return 0;
    };
    shop.and_then(|shop| shop["shopGroup"].as_object())
        .into_iter()
        .flat_map(|groups| groups.values())
        .filter_map(|group| group["shopGood"].as_object())
        .flat_map(|goods| goods.iter())
        .filter(|(_, good)| good["item"]["id"].as_str() == Some(item_id))
        .fold(0i64, |sum, (id, good)| {
            let quantity = good["item"]["count"].as_i64().unwrap_or(0).max(0);
            sum.saturating_add(
                super::bought_count(entry, id)
                    .max(0)
                    .saturating_mul(quantity),
            )
        })
}
