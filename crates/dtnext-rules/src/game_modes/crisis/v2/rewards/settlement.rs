use std::collections::BTreeMap;

use dtnext_rules_core::item::consumable::{self, GrantSource};
use dtnext_rules_core::item::{is_consumable_type, status_field};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{merge_item, ITEM_TYPE_ENUM};
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};

use super::super::{prepare_root, progress, ROOT};
use super::{invalid_reward, COIN_ID, COIN_TYPE};
use crate::grant::grant_rewards;

pub(super) fn grant(
    draft: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: Vec<RewardBundle>,
) -> RuleResult<Vec<GrantedItem>> {
    check_capacity(draft, &rewards)?;
    let coin = rewards
        .iter()
        .filter(|reward| reward.item_type == COIN_TYPE)
        .try_fold(0i64, |total, reward| total.checked_add(reward.count))
        .or_internal("危机合约 V2 商店币奖励溢出")?;

    prepare_root(draft, None)?;
    let mut items = Vec::new();
    if coin > 0 {
        items.push(grant_coin(draft, coin)?);
    }
    for reward in rewards
        .into_iter()
        .filter(|reward| reward.item_type != COIN_TYPE)
    {
        let item = grant_item(draft, package, now, reward)?;
        merge_item(&mut items, item);
    }
    Ok(items)
}

// 通用发奖按库存路径累加，回包按物品 ID 和类型合并，两者都可能饱和截断。
fn check_capacity(state: &mut PlayerState, rewards: &[RewardBundle]) -> RuleResult {
    let mut totals = BTreeMap::<(&str, &str), i64>::new();
    let mut balances = BTreeMap::<Vec<&str>, i64>::new();
    for reward in rewards {
        let total = totals.entry((&reward.id, &reward.item_type)).or_default();
        *total = total.checked_add(reward.count).ok_or_else(invalid_reward)?;
        if let Some(path) = balance_path(reward) {
            let balance = balances.entry(path).or_default();
            *balance = balance
                .checked_add(reward.count)
                .ok_or_else(invalid_reward)?;
        }
    }
    for (path, count) in balances {
        let current = state.get_i64_or_zero(&path);
        RuleError::internal_if(
            current.checked_add(count).is_none(),
            "危机合约 V2 奖励库存溢出",
        )?;
    }
    Ok(())
}

fn balance_path(reward: &RewardBundle) -> Option<Vec<&str>> {
    let ty = reward.item_type.as_str();
    let id = reward.id.as_str();
    if let Some(field) = status_field(ty) {
        return Some(vec!["status", field]);
    }
    match ty {
        "FURN" => Some(vec!["building", "furniture", id, "count"]),
        // 消耗品由实际选中的实例核验数量上限。
        _ if is_consumable_type(ty) => None,
        COIN_TYPE | "CHAR_SKIN" | "PLAYER_AVATAR" | "HOME_BACKGROUND" | "AP_GAMEPLAY" => None,
        _ => Some(vec!["inventory", id]),
    }
}

fn grant_coin(draft: &mut PlayerState, count: i64) -> RuleResult<GrantedItem> {
    let shop = draft
        .object_row(&[ROOT, "shop"])
        .filter(|row| row.is_object())
        .or_internal("危机合约 V2 商店状态无效")?;
    let current = match shop.member("coin") {
        None => 0,
        Some(value) => value
            .as_i64()
            .filter(|n| *n >= 0)
            .or_internal("危机合约 V2 商店币余额无效")?,
    };
    let total = current
        .checked_add(count)
        .or_internal("危机合约 V2 商店币余额溢出")?;
    progress::write(draft, &[ROOT, "shop", "coin"], json!(total))?;
    Ok(GrantedItem {
        id: COIN_ID.to_owned(),
        count,
        ty: COIN_TYPE.to_owned(),
    })
}

fn grant_item(
    draft: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: RewardBundle,
) -> RuleResult<GrantedItem> {
    if is_consumable_type(&reward.item_type) {
        let expiry = consumable_expiry(package, &reward)?;
        consumable::grant(draft, &reward.id, &reward.item_type, reward.count, expiry, GrantSource::Crisis)?;
    } else {
        let granted = grant_rewards(draft, package, now, std::slice::from_ref(&reward))?;
        if !matches!(granted.as_slice(), [item] if item.id == reward.id
            && item.ty == reward.item_type && item.count == reward.count)
        {
            return Err(RuleError::internal("危机合约 V2 奖励未完整发放"));
        }
    }
    Ok(GrantedItem {
        id: reward.id,
        count: reward.count,
        ty: reward.item_type,
    })
}

// 当前赛季仅模组数据整合块按永久礼包发放。未见同物品的官服实例，不能推广到其他礼包。
fn consumable_expiry(package: Option<&Package>, reward: &RewardBundle) -> RuleResult<i64> {
    let package = package.ok_or_else(invalid_reward)?;
    let item_type = package
        .record(ITEM_TABLE, ITEMS_CONTAINER, &reward.id)
        .and_then(|item| item.i64("ItemType"))
        .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
    let pack = package.record(ITEM_TABLE, "ItemPackInfos", &reward.id);
    let time_limited = package
        .contains_key(ITEM_TABLE, "ItemTimeLimit", &reward.id)
        .ok_or_else(invalid_reward)?;
    if reward.item_type != "ITEM_PACK"
        || reward.id != "itempack_mod_4"
        || item_type != Some("ITEM_PACK")
        || !pack.is_some_and(|pack| {
            pack.str("PackId") == Some(reward.id.as_str())
                && pack.list("Content").is_some_and(|list| !list.is_empty())
        })
        || time_limited
    {
        return Err(RuleError::internal(
            "危机合约 V2 消耗品缺少已核验的永久期限定义",
        ));
    }
    Ok(-1)
}
