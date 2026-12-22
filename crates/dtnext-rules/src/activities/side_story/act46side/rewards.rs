use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};
use super::content::Stage;
use crate::grant::grant_rewards_with_chars;

const RANDOM_MATERIAL_VOUCHER: &str = "VOUCHER_MGACHA";

pub(super) fn grant(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &Stage,
) -> RuleResult<Vec<Value>> {
    // Preflight the whole reward batch before granting anything. The native
    // stage declares item and count; it does not declare an instance expiry.
    for reward in &stage.rewards {
        let native_type = package
            .record(ITEM_TABLE, ITEMS_CONTAINER, &reward.id)
            .and_then(|item| item.i64("ItemType"))
            .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
        if reward.item_type == RANDOM_MATERIAL_VOUCHER
            || native_type == Some(RANDOM_MATERIAL_VOUCHER)
        {
            RuleError::internal_if(native_type != Some(reward.item_type.as_str()), "活动结算道具类型与内容包不一致")?;
            return Err(RuleError::internal(format!(
                "原包缺少活动结算道具实例的有效期：{} / {}", stage.id, reward.id
            )));
        }
    }
    let mut items = Vec::new();
    for reward in &stage.rewards {
        items.extend(grant_rewards_with_chars(state, package, now, std::slice::from_ref(reward))?.reward_items);
    }
    Ok(items)
}
