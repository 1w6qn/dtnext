use dtnext_rules::{default_activity, mission};

use crate::{ShardError, ShardReply, ShardResult, ShardWorker, anyhow_to_shard, persist, response};

impl ShardWorker {
    pub(crate) fn refresh_default_activity(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_activity_if_needed(
            uid, now, persist::OP_DEFAULT_ACTIVITY,
            |state, package, now| {
                default_activity::needs_refresh(state, package, now)
                    || (default_activity::rewarding(package, now) && default_activity::entered(state))
            },
            |state, package, now| {
                default_activity::refresh(state, package, now)?;
                mission::refresh_default_activity_missions(state, package, now)
            },
        )
    }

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
        Ok(ShardReply::plain(response::default_activity_shop_info_body(&shop)))
    }

    pub(crate) fn default_activity_exchange_shop(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        good_id: &str,
        count: i64,
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_DEFAULT_ACTIVITY, "活动内容包不可用", |player, package| {
            let item = default_activity::buy(
                &mut player.player,
                package,
                now,
                activity_id,
                good_id,
                count,
            )?;
            let mut item = item.to_json();
            item["charGet"] = serde_json::Value::Null;
            let item = serde_json::to_vec(&item)?;
            let delta = player.take_delta_part();
            Ok(response::default_activity_exchange_shop_body(
                &item,
                delta.as_bytes(),
            ))
        })
    }
}
