use dtnext_rules_core::activity::act46side::{ACTIVITY_TYPE, ORIGINAL, RERUN};
use dtnext_rules_core::prelude::*;

pub(crate) const RERUN_SHOP: &str = "shop_act46sre";
crate::activities::shared::currency::edition_shops! {
    grant, sync;
    [
        (ORIGINAL, "shop_act46side", "act46side_token_detector"),
        (RERUN, RERUN_SHOP, "act46side_token_detector_rep_1"),
    ]
    => |state, edition, shop, item, gain| {
        let shop_path = ["tshop", shop];
        let shop_coin = ["tshop", shop, "coin"];
        let activity_coin = ["activity", ACTIVITY_TYPE, edition, "coin"];
        let inventory = ["inventory", item];
        let saved = state
            .get_i64(&shop_coin)
            .or_else(|| state.get_i64(&activity_coin).filter(|count| *count != 0))
            .or_else(|| state.get_i64(&inventory))
            .unwrap_or(0);
        let balance = saved.checked_add(gain).filter(|_| saved >= 0).or_internal("观测站后勤处余额无效")?;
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
}
