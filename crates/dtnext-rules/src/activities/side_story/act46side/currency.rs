//! 观测站后勤处首开和复刻共用同一套余额校验与镜像更新。

use dtnext_rules_core::activity::act46side::{ACTIVITY_TYPE, ORIGINAL, RERUN};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;

use crate::RuleError;

pub(crate) const RERUN_SHOP: &str = "shop_act46sre";
pub(crate) const CURRENCIES: [(&str, &str, &str); 2] = [
    (ORIGINAL, "shop_act46side", "act46side_token_detector"),
    (RERUN, RERUN_SHOP, "act46side_token_detector_rep_1"),
];

pub(crate) fn grant(state: &mut PlayerState, reward: &RewardBundle) -> Result<bool, RuleError> {
    let Some((edition, shop, item)) = CURRENCIES
        .into_iter()
        .find(|(_, _, item)| *item == reward.id.as_str())
    else {
        return Ok(false);
    };
    credit(state, edition, shop, item, reward.count)?;
    Ok(true)
}

pub(crate) fn sync(state: &mut PlayerState, edition: &str) -> Result<(), RuleError> {
    if let Some((edition, shop, item)) = CURRENCIES
        .into_iter()
        .find(|(activity, _, _)| *activity == edition)
    {
        credit(state, edition, shop, item, 0)?;
    }
    Ok(())
}

fn credit(
    state: &mut PlayerState,
    edition: &str,
    shop: &str,
    item: &str,
    gain: i64,
) -> Result<(), RuleError> {
    let shop_path = ["tshop", shop];
    let shop_coin = ["tshop", shop, "coin"];
    let activity_coin = ["activity", ACTIVITY_TYPE, edition, "coin"];
    let inventory = ["inventory", item];
    let saved = state
        .get_i64(&shop_coin)
        .or_else(|| state.get_i64(&activity_coin).filter(|count| *count != 0))
        .or_else(|| state.get_i64(&inventory))
        .unwrap_or(0);
    let balance = saved
        .checked_add(gain)
        .filter(|_| saved >= 0)
        .ok_or_else(|| RuleError::internal("观测站后勤处余额无效"))?;
    if !state.contains(&shop_path) {
        state.set_value(
            &shop_path,
            serde_json::json!({"coin": balance, "info": [], "progressInfo": {}}),
        )?;
    } else {
        state.set_i64(&shop_coin, balance)?;
    }
    state.set_i64(&activity_coin, balance)?;
    // 旧通用发奖曾将探测器写入背包，结转后只保留活动和商店余额。
    if state.contains(&inventory) {
        state.inventory_remove_with_delta(item)?;
    }
    Ok(())
}
