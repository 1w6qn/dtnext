use dtnext_rules::default_activity;

use crate::{ShardError, ShardReply, ShardResult, ShardWorker, anyhow_to_shard, response};

impl ShardWorker {
    pub(crate) fn default_activity_shop_info(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
    ) -> ShardResult {
        let package = self
            .resources
            .package
            .clone()
            .ok_or_else(|| ShardError::unavailable("活动内容包不可用"))?;
        let state = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        let shop = default_activity::get_shop(state, &package, now, activity_id)?;
        let shop = serde_json::to_vec(&shop)?;
        Ok(ShardReply::plain(response::event_routes_default_activity_shop_info_body(&shop)))
    }
}
