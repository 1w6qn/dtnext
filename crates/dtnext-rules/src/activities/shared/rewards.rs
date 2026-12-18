//! 活动按回执和物品语义选择发奖方式。调用方始终提供内容包与业务时间。

use dtnext_data::Package;
use dtnext_rules_core::reward::{GrantOutcome, GrantedItem, RewardBundle};
use serde_json::Value;

use crate::RuleError;

pub(crate) trait ActivityRewards {
    /// 单件只检查是否入账，不构造批量回执。
    fn grant_reward(
        &mut self,
        package: &Package,
        now: i64,
        reward: &RewardBundle,
    ) -> Result<bool, RuleError>;

    fn grant_rewards(
        &mut self,
        package: &Package,
        now: i64,
        rewards: &[RewardBundle],
    ) -> Result<Vec<GrantedItem>, RuleError>;

    /// 干员获取和 charGet 明细必须来自同一次发放。
    fn grant_rewards_with_chars(
        &mut self,
        package: &Package,
        now: i64,
        rewards: &[RewardBundle],
    ) -> Result<GrantOutcome, RuleError>;

    /// 校验活动消耗品有效期，未实际入账时返回错误。
    fn grant_activity_rewards(
        &mut self,
        package: &Package,
        now: i64,
        activity_id: &str,
        rewards: &[RewardBundle],
        expiries: Option<&Value>,
    ) -> Result<Vec<GrantedItem>, RuleError>;

    fn grant_activity_potential(
        &mut self,
        package: &Package,
        now: i64,
        reward: &RewardBundle,
    ) -> Result<Value, RuleError>;

    fn grant_gallery_bundles(
        &mut self,
        package: &Package,
        now: i64,
        rewards: &[RewardBundle],
    ) -> Result<Vec<GrantedItem>, RuleError>;
}
