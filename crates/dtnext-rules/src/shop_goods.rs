use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use serde_json::Value;

use crate::RuleError;

pub trait ShopPreview {
    fn preview_goods(&self, shop_id: &str, now: i64) -> Option<Value>;
}

pub(crate) trait ShopRewards {
    fn grant_template_reward(
        &mut self,
        package: &Package,
        now: i64,
        reward: &RewardBundle,
    ) -> Result<Vec<Value>, RuleError>;
}
