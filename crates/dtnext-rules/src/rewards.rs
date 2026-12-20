use dtnext_data::Package;
use dtnext_rules_core::reward::{GrantOutcome, GrantedItem, RewardBundle};

use crate::RuleError;

pub(crate) trait RewardGrants {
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
}
