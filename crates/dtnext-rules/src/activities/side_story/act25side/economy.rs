use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{positive_replication_exchange, split_furniture};
use dtnext_rules_core::activity::act25side::{
    ORIGINAL, ORIGINAL_COIN, ORIGINAL_SHOP, RERUN, RERUN_COIN, RERUN_SHOP,
};
use super::KIND;
use crate::activities::shared::currency::ShopCoin;

crate::activities::shared::currency::edition_shops! {
    grant_currency, sync_currency;
    [(ORIGINAL, ORIGINAL_SHOP, ORIGINAL_COIN), (RERUN, RERUN_SHOP, RERUN_COIN)]
    => |state, edition, shop, _item, gain| {
        let wallet = ShopCoin::new(shop, ["activity", KIND, edition, "actCoin"]);
        let balance = wallet.balance(state).max(0).checked_add(gain).or_internal("孤星商店余额溢出")?;
        wallet.write(state, balance)
    }
}

pub(crate) fn coin_mirror(shop: &str) -> Option<[&'static str; 4]> {
    let (edition, _, _) = CURRENCIES.into_iter().find(|&(_, id, _)| id == shop)?;
    Some(["activity", KIND, edition, "actCoin"])
}

/// 复刻商店与指令目录使用相同的家具持有上限和情报凭证档位。
pub(crate) fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> RuleResult<Vec<RewardBundle>> {
    let Some((limit, value)) = positive_replication_exchange(package, RERUN, &reward.id) else {
        return Ok(vec![reward.clone()]);
    };
    split_furniture(state, reward, limit, |duplicates| {
        value.checked_mul(duplicates).or_internal("孤星复刻家具兑换数量溢出")
    })
}
