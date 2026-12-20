use dtnext_data::Package;
use dtnext_rules_core::reward::{GrantedItem, RewardBundle};
use serde_json::Value;

use crate::RuleError;

pub(crate) trait ActivityRewards {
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
