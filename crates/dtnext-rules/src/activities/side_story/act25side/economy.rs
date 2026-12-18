use dtnext_data::Package;
use dtnext_rules_core::reward::{positive_replication_exchange, split_furniture, RewardBundle};
use dtnext_state::PlayerState;

use dtnext_rules_core::activity::act25side::{
    ORIGINAL, ORIGINAL_COIN, ORIGINAL_SHOP, RERUN, RERUN_COIN, RERUN_SHOP,
};
use super::KIND;
use crate::activities::shared::currency::ShopCoin;
use crate::RuleError;

pub(crate) fn coin_mirror(shop: &str) -> Option<[&'static str; 4]> {
    let edition = match shop {
        ORIGINAL_SHOP => ORIGINAL,
        RERUN_SHOP => RERUN,
        _ => return None,
    };
    Some(["activity", KIND, edition, "actCoin"])
}

pub(super) fn sync_currency(state: &mut PlayerState, edition: &str) -> Result<(), RuleError> {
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
    let wallet = ShopCoin::new(shop, mirror);
    let balance = wallet
        .balance(state)
        .max(0)
        .checked_add(count)
        .ok_or_else(|| RuleError::internal("孤星商店余额溢出"))?;
    wallet.write(state, balance)
}

/// 复刻商店与指令目录使用相同的家具持有上限和情报凭证档位。
pub(crate) fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> Result<Vec<RewardBundle>, RuleError> {
    let Some((limit, value)) = positive_replication_exchange(package, RERUN, &reward.id) else {
        return Ok(vec![reward.clone()]);
    };
    split_furniture(state, reward, limit, |duplicates| {
        value
            .checked_mul(duplicates)
            .ok_or_else(|| RuleError::internal("孤星复刻家具兑换数量溢出"))
    })
}
