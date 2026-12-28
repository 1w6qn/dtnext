use dtnext_rules::act3d0;

use crate::{anyhow_to_shard, response, ShardError, ShardReply, ShardResult, ShardWorker};

impl ShardWorker {
    pub(crate) fn act3d0_gacha_info(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
    ) -> ShardResult {
        let package = self
            .resources
            .package
            .clone()
            .ok_or_else(|| ShardError::unavailable("火蓝之心内容包不可用"))?;
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let info = act3d0::gacha_info(&mut player.player, &package, now, activity_id)?;
        let info = serde_json::to_vec(&info)?;
        Ok(ShardReply::plain(response::event_routes_act3d0_get_gacha_info_body(
            &info,
        )))
    }
}
