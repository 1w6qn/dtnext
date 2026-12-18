//! 目录预览不读取玩家购买记录，商品发放在购买方的候选态上完成。

use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use serde_json::Value;

use crate::RuleError;

pub trait ShopPreview {
    fn preview_goods(&self, shop_id: &str, now: i64) -> Option<Value>;
}

pub(crate) trait ShopRewards {
    /// 保留模板商店专属的干员、名片皮肤等商品回执。
    fn grant_template_reward(
        &mut self,
        package: &Package,
        now: i64,
        reward: &RewardBundle,
    ) -> Result<Vec<Value>, RuleError>;
}
