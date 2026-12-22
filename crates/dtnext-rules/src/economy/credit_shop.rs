//! 信用商店的分组和解锁顺序来自当前包；客户端不分发每日随机货架或合同价格。
use dtnext_rules_core::prelude::*;
use crate::calendar::civil_from_days;
use dtnext_rules_core::tables::SHOP_CLIENT_TABLE;

const CREDIT_UNLOCK_FIELD: &str = "CreditUnlockGroup";
pub const RESET_OFFSET_SECS: i64 = 4 * 3600;
const DAY_KEY: [&str; 2] = ["shop", "socialDay"];
const CARRYOVER_DAY: &[&str] = &["shop", "creditCarryoverDay"];

/// 同一内容包声明的跨日余额上限，不限制当天的信用获取。
pub fn diagnostic_credit_limit(package: &Package) -> Option<i64> {
    use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};

    package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?
        .i64("CreditLimit")
        .filter(|limit| *limit > 0)
}

/// Importing a save without our day marker only establishes the baseline.
pub fn settle_daily_carryover(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<bool> {
    let Some(limit) = diagnostic_credit_limit(package) else { return Ok(false) };
    let day = crate::reset::game_day_key(now);
    let previous = crate::ext::ext_get_i64(state, CARRYOVER_DAY);
    if previous.is_some_and(|known| known >= day) {
        return Ok(false);
    }
    state.try_update(|candidate| {
        if previous.is_some() {
            let currency = dtnext_state::WalletCurrency::SocialPoint;
            let balance = candidate.wallet_balance(currency);
            if balance > limit {
                candidate.wallet_set(currency, limit)?;
            }
        }
        crate::ext::ext_set_i64(candidate, CARRYOVER_DAY, day)
    })
}

pub fn day_index(now: i64) -> i64 {
    (now + RESET_OFFSET_SECS).div_euclid(86_400)
}

pub fn social_prefix(now: i64) -> String {
    let (year, month, day) = civil_from_days(day_index(now));
    format!("SOCIAL{year}{month:02}{day:02}")
}

// 导入存档可能缺少 dnExt 日序，此时用 SOCIAL<yyyymmdd> 识别当天购买记录。
pub fn refresh_daily(state: &mut PlayerState, now: i64) -> RuleResult<bool> {
    let day = day_index(now);
    if crate::ext::ext_get_i64(state, &DAY_KEY) == Some(day) {
        return Ok(false);
    }
    let today = social_prefix(now);
    let saved_shop = state
        .get(&["shop", "SOCIAL", "curShopId"])
        .and_then(|value| value.as_str().map(str::to_string));
    if saved_shop.as_deref() == Some(today.as_str()) {
        crate::ext::ext_set_i64(state, &DAY_KEY, day)?;
        return Ok(true);
    }
    state.set_value(&["shop", "SOCIAL", "info"], json!([]))?;
    state.set_value(&["shop", "SOCIAL", "curShopId"], json!(today))?;
    crate::ext::ext_set_i64(state, &DAY_KEY, day)?;
    Ok(true)
}

struct ContractTier {
    group: String,
    char_id: String,
}

fn contract_tiers(package: Option<&Package>, now: i64) -> Vec<ContractTier> {
    let package = some_or!(package, return Vec::new());
    let mut rows = Vec::new();
    for group in package.keys(SHOP_CLIENT_TABLE, CREDIT_UNLOCK_FIELD).unwrap_or_default() {
        let record = some_or!(package.record(SHOP_CLIENT_TABLE, CREDIT_UNLOCK_FIELD, &group), continue);
        let started = record.i64_or_zero("StartDateTime");
        if started > now {
            continue;
        }
        let entries = some_or!(record.list("CharDict"), continue);
        for i in 0..entries.len() {
            let entry = some_or!(entries.table(i), continue);
            let char_id = some_or!(entry.nonempty_str("CharId"), continue);
            rows.push((
                started,
                entry.i64("SortId").unwrap_or(i as i64),
                ContractTier { group: group.clone(), char_id: char_id.to_string() },
            ));
        }
    }
    rows.sort_by(|a, b| (a.0, &a.2.group, a.1).cmp(&(b.0, &b.2.group, b.1)));
    rows.into_iter().map(|(_, _, tier)| tier).collect()
}

fn char_purchase(state: &mut PlayerState) -> Map<String, Value> {
    state
        .get(&["shop", "SOCIAL", "charPurchase"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn count_owned(purchases: &Map<String, Value>, char_id: &str) -> i64 {
    purchases.get(char_id).and_then(Value::as_i64).unwrap_or(0).max(0)
}

/// 将今日购买还原为开店时的已购数量；本日已售合同仍在原位。
fn contract_progress<'a>(tiers: &'a [ContractTier], purchased: &Map<String, Value>) -> Option<&'a str> {
    use std::collections::BTreeMap;

    let mut owned_by_char: BTreeMap<&str, i64> = BTreeMap::new();
    let mut next = None;
    for tier in tiers {
        let remaining = owned_by_char.entry(&tier.char_id)
            .or_insert_with(|| count_owned(purchased, &tier.char_id));
        if *remaining > 0 {
            *remaining -= 1;
        } else {
            next = next.or(Some(tier));
        }
    }
    next.or_else(|| tiers.last()).map(|tier| tier.group.as_str())
}

pub fn social_good_list(state: &mut PlayerState, package: Option<&Package>, now: i64) -> Value {
    let purchases = char_purchase(state);
    let tiers = contract_tiers(package, now);
    let group = contract_progress(&tiers, &purchases);
    // UnlockNum 是累计花费门槛，不是售价或玩家的真实消费。旧的个人货架不是当天的商品。
    let spent = state.get_i64_or_zero(&["shop", "SOCIAL", "costSocialPoint"]);
    json!({
        "goodList": [], "charPurchase": purchases, "costSocialPoint": spent,
        "creditGroup": group.unwrap_or_default(), "curShopId": social_prefix(now),
    })
}
