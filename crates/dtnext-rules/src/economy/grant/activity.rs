//! 活动奖励按既有优先级分发。只有 None 允许继续尝试普通入账。

use dtnext_data::Package;
use dtnext_rules_core::mission::collection;
use dtnext_rules_core::reward::{GrantOutcome, RewardBundle};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::activities::shared::rewards::ActivityRewards;
use crate::activities::shared::sidestory::SideStory;
use crate::{GrantedItem, RuleError};

/// 批量入口需要返回积分结算后的实际明细，空明细也表示活动已处理。
pub(super) fn try_grant_batch(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    let Some(package) = package.filter(|_| reward.item_type == "ACTIVITY_ITEM" && reward.count > 0)
    else {
        return Ok(None);
    };
    if let Some(items) =
        crate::autochess_verify1::progression::grant_points(state, package, now, reward)?
    {
        return Ok(Some(items));
    }
    grant_multiplay_points(state, package, now, reward)
}

fn grant_multiplay_points(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    if let Some(items) = crate::multiplay_verify2::grant_points(state, package, now, reward)? {
        return Ok(Some(items));
    }
    crate::multiplay_v3::grant_points(state, package, now, reward)
}

/// 活动明确拒绝发放时返回 Some(false)，不能继续写入背包。
pub(super) fn try_grant(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<Option<bool>, RuleError> {
    let id = reward.id.as_str();
    let ty = reward.item_type.as_str();
    if matches!(ty, "ACTIVITY_ITEM" | "ACT1VHALFIDLE_ITEM") && id.starts_with("act1vhalfidle_") {
        let Some(package) = package else {
            return Ok(Some(false));
        };
        return crate::halfidle::grant_activity_item(state, package, now, reward).map(Some);
    }
    if ty == "ITEM_PACK" && id == crate::halfidle::ELITE_PACK {
        let Some(package) = package else {
            return Ok(Some(false));
        };
        for item in crate::halfidle::elite_pack_contents(package, reward)? {
            if !crate::halfidle::grant_activity_item(state, package, now, &item)? {
                return Err(RuleError::internal("次生预案精英进阶信物内容无法发放"));
            }
        }
        return Ok(Some(true));
    }
    if matches!(ty, "FLOAT_PARADE" | "ACTIVITY_ITEM") {
        if let Some(pkg) = package {
            if ty == "ACTIVITY_ITEM" {
                if let Some(granted) = grant_multiplay_points(state, pkg, now, reward)? {
                    return Ok(Some(!granted.is_empty()));
                }
            }
            if let Some(granted) = collection::grant_points(state, pkg, now, reward)? {
                return Ok(Some(granted));
            }
        }
    }
    Ok(match ty {
        "ACTIVITY_ITEM" | "ACTIVITY_COIN" | "ET_STAGE"
            if crate::act3d0::grant_activity_item(state, package, now, reward)? => Some(true),
        "ACTIVITY_COIN" | "ACTIVITY_ITEM" if crate::act11d0::grant_currency(state, reward)? => Some(true),
        "ACTIVITY_ITEM"
            if crate::story_collection::grant_currency(state, package, reward)?
                || crate::story_collection::legacy::grant_currency(state, reward)? => Some(true),
        "CHARM" => Some(crate::act12side::grant_charm(state, package, now, reward)?),
        "ACTIVITY_ITEM" if crate::act12side::grant_activity_item(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act13d5::grant_securities(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act24side::grant_activity_item(state, package, now, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act27side::event::grant_currency(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act45side::grant_currency(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act46side::currency::grant(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act13side::grant_activity_item(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act17side::grant_compass(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act19side::grant_currency(state, reward)? => Some(true),
        "ACTIVITY_COIN" | "ACTIVITY_ITEM" | "ACT_CART_COMPONENT"
            if crate::act20side::grant_item(state, package, now, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act21side::economy::grant_currency(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act25side::grant_currency(state, reward)? => {
            Some(true)
        }
        "ACTIVITY_ITEM" if crate::act29side::grant_activity_item(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act32side::grant_currency(state, package, now, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act36side::grant_recipe(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act42side::economy::grant_currency(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act38side::grant_currency(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::act44side::grant_currency(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if SideStory::grant(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::interlock::grant_points(state, package, now, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::activity_checkin::year5::grant_currency(state, reward)? => Some(true),
        "ACTIVITY_ITEM" if crate::mainss::grant_currency(state, package, reward)? => Some(true),
        "ACTIVITY_COIN"
            if match package {
                Some(package) => crate::default_activity::grant_currency(state, package, now, reward)?,
                None => false,
            } =>
        {
            Some(true)
        }
        "ACTIVITY_ITEM" | "ACTIVITY_COIN"
            if match package {
                Some(package) => crate::act9d0::grant_currency(state, package, now, reward)?,
                None => false,
            } =>
        {
            Some(true)
        }
        _ => None,
    })
}

impl ActivityRewards for PlayerState {
    fn grant_reward(
        &mut self,
        package: &Package,
        now: i64,
        reward: &RewardBundle,
    ) -> Result<bool, RuleError> {
        super::grant_reward(self, Some(package), now, reward)
    }

    fn grant_rewards(
        &mut self,
        package: &Package,
        now: i64,
        rewards: &[RewardBundle],
    ) -> Result<Vec<GrantedItem>, RuleError> {
        super::grant_rewards(self, Some(package), now, rewards)
    }

    fn grant_rewards_with_chars(
        &mut self,
        package: &Package,
        now: i64,
        rewards: &[RewardBundle],
    ) -> Result<GrantOutcome, RuleError> {
        super::grant_rewards_with_chars(self, package, now, rewards)
    }

    fn grant_activity_rewards(
        &mut self,
        package: &Package,
        now: i64,
        activity_id: &str,
        rewards: &[RewardBundle],
        expiries: Option<&Value>,
    ) -> Result<Vec<GrantedItem>, RuleError> {
        super::grant_activity_rewards(self, package, now, activity_id, rewards, expiries)
    }

    fn grant_activity_potential(
        &mut self,
        package: &Package,
        now: i64,
        reward: &RewardBundle,
    ) -> Result<Value, RuleError> {
        super::grant_activity_potential(self, package, now, reward)
    }

    fn grant_gallery_bundles(
        &mut self,
        package: &Package,
        now: i64,
        rewards: &[RewardBundle],
    ) -> Result<Vec<GrantedItem>, RuleError> {
        super::gallery::grant_bundles(self, package, now, rewards)
    }
}
