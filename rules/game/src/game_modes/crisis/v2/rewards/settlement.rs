use dtnext_rules_core::item::is_consumable_type;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::merge_item;

use super::super::{prepare_root, progress, ROOT};
use super::{COIN_ID, COIN_TYPE};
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
        RuleError::internal_if(
            is_consumable_type(&reward.item_type),
            "危机合约 V2 消耗品缺少已核验的来源期限",
        )?;
        grant_exact(draft, package, now, &reward, None)?;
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
