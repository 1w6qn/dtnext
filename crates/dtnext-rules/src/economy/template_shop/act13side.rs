use dtnext_rules_core::prelude::*;
use super::catalog::{furniture, material, rarity_shop, Group, Offer, Token, PRICES_200};

pub(super) const ORIGINAL: &str = "shop_act13side";
const RERUN: &str = "shop_act13sre";

// 两期价格与库存取 PRTS 商业展销表，家具编号顺序按存档 act13side_11 至 _15 核对。
const FURNITURE: &[Offer] = &[
    furniture("furni_kazimierz_downlight_01", 75),
    furniture("furni_kazimierz_chair2_R_01", 75),
    furniture("furni_kazimierz_chair_R_01", 90),
    furniture("furni_kazimierz_partition_01", 160),
    furniture("furni_kazimierz_wallpaper_01", 85),
    furniture("furni_kazimierz_floor_01", 85),
    furniture("furni_kazimierz_LED_F_01", 100),
];
const ORIGINAL_GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    material("mod_unlock_token", 75, 2),
    material("30125", 100, 5),
    material("30044", 45, 10),
    material("30104", 40, 10),
    material("30084", 40, 10),
    material("30014", 30, 10),
];
const ORIGINAL_PURPLE: &[Offer] = &[
    material("30053", 13, 15),
    material("31053", 12, 15),
    material("31013", 12, 15),
    material("30103", 15, 15),
    ("4001", "GOLD", 5000, 7, 120),
    ("2004", "CARD_EXP", 2, 5, 30),
    ("2003", "CARD_EXP", 2, 3, 50),
    ("2002", "CARD_EXP", 2, 1, 150),
    material("3303", 4, 25),
    material("3302", 2, 50),
];
const ORIGINAL_GREY: &[Offer] = &[
    material("30012", 3, 40),
    material("30022", 4, 30),
    material("30032", 4, 30),
    material("30042", 5, 25),
    material("30052", 5, 25),
    material("30062", 6, 20),
    material("3211", 6, 4),
    ("3401", "MATERIAL", 10, 2, 200),
    ("4001", "GOLD", 20, 1, -1),
];
const RERUN_GOLD: &[Offer] = &[
    ("7003", "TKT_GACHA", 1, 150, 3),
    material("30145", 100, 1),
    material("31024", 35, 3),
    material("30084", 35, 3),
    material("30014", 25, 3),
];
const RERUN_PURPLE: &[Offer] = &[
    material("30043", 10, 5),
    material("31023", 10, 5),
    ("4001", "GOLD", 5000, 7, 20),
    ("2004", "CARD_EXP", 2, 5, 5),
    ("2003", "CARD_EXP", 2, 3, 10),
    ("2002", "CARD_EXP", 2, 1, 20),
    material("3303", 4, 10),
    material("3302", 2, 20),
];
const RERUN_GREY: &[Offer] = &[
    material("30052", 3, 8),
    material("30042", 3, 8),
    material("30012", 2, 8),
    material("3211", 6, 5),
    ("4001", "GOLD", 20, 1, -1),
];

pub(super) fn builtin_shops() -> Map<String, Value> {
    [
        (
            ORIGINAL,
            "act13side_token_model",
            1_635_739_200,
            1_638_129_599,
            [ORIGINAL_GOLD, ORIGINAL_PURPLE, ORIGINAL_GREY],
        ),
        (
            RERUN,
            "act13side_token_model_rep_1",
            1_663_833_600,
            1_664_999_999,
            [RERUN_GOLD, RERUN_PURPLE, RERUN_GREY],
        ),
    ]
    .into_iter()
    .map(|(shop, coin, start, end, offers)| {
        let mut groups = offers.map(Group::new);
        groups[0].tokens = &[Token {
            progress_id: "char_wildmn_progress",
            item: "p_char_496_wildmn",
            name: "野鬃的信物",
            prices: PRICES_200,
        }];
        groups[0].furniture = FURNITURE;
        let catalog = rarity_shop(shop, "商业展销", coin, start, end, None, &groups);
        (shop.to_owned(), catalog)
    })
    .collect()
}

pub(super) fn convert_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    shop_id: &str,
    original_shop: Option<&Value>,
    rewards: &mut Vec<RewardBundle>,
) -> RuleResult {
    if shop_id != RERUN {
        return Ok(());
    }
    let Some(package) = package else {
        return Ok(());
    };
    let Some(entries) = super::replication_entries(package, "act13sre") else {
        return Ok(());
    };
    let mut converted = Vec::new();
    for reward in rewards
        .iter_mut()
        .filter(|reward| reward.item_type == "FURN")
    {
        let Some((row, item)) = super::matching_replication_items(entries, &reward.id).next() else {
            continue;
        };
        let cap = item.i64_or_zero("Count");
        if cap <= 0 {
            continue;
        }
        let owned = state.get_i64_or_zero(&["building", "furniture", &reward.id, "count"]);
        let purchased = original_purchases(state, original_shop, &reward.id);
        let to_convert = dtnext_rules_core::reward::duplicate_count(reward.count, owned.max(purchased), cap);
        if to_convert == 0 {
            continue;
        }
        let replacement = row
            .table("ReplicateTokenItem")
            .and_then(|item| super::replication_voucher(package, item))
            .or_internal("长夜临光家具的情报凭证配置无效")?;
        let amount = replacement
            .count
            .checked_mul(to_convert).or_internal("长夜临光家具的情报凭证数量溢出")?;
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
            let quantity = good["item"]["count"].i64_or_zero().max(0);
            sum.saturating_add(
                super::bought_count(entry, id)
                    .max(0)
                    .saturating_mul(quantity),
            )
        })
}
