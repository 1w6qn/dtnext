use dtnext_rules_core::item::is_consumable_type;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{merge_item, ITEM_TYPE_ENUM};
use dtnext_rules_core::tables::ITEM_TABLE;

use super::super::{prepare_root, progress, ROOT};
use super::{invalid_reward, COIN_ID, COIN_TYPE};
use crate::grant::{checked_totals, grant_exact};

pub(super) fn grant(
    draft: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: Vec<RewardBundle>,
) -> RuleResult<Vec<RewardBundle>> {
    checked_totals(draft, rewards.iter().filter(|reward| reward.item_type != COIN_TYPE))
        .or_internal("危机合约 V2 奖励数量或库存溢出")?;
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
        let expiry = is_consumable_type(&reward.item_type)
            .then(|| consumable_expiry(package, &reward)).transpose()?;
        grant_exact(draft, package, now, &reward, expiry)?;
        merge_item(&mut items, reward);
    }
    Ok(items)
}

fn grant_coin(draft: &mut PlayerState, count: i64) -> RuleResult<RewardBundle> {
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
    Ok(RewardBundle::new(COIN_ID, count, COIN_TYPE))
}

// 当前赛季仅模组数据整合块按永久礼包发放。未见同物品的官服实例，不能推广到其他礼包。
fn consumable_expiry(package: Option<&Package>, reward: &RewardBundle) -> RuleResult<i64> {
    let package = package.ok_or_else(invalid_reward)?;
    let item_type = package
        .item(&reward.id)
        .and_then(|item| item.i64("ItemType"))
        .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
    let pack = package.item_pack(&reward.id);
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
