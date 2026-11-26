use dtnext_rules::{default_activity, mission};

use super::{ShardError, ShardResult, ShardWorker, anyhow_to_shard, persist, response};

impl ShardWorker {
    pub(super) fn refresh_default_activity(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let state = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        if !default_activity::needs_refresh(state, &package, now)
            && !(default_activity::rewarding(&package, now) && default_activity::entered(state))
        {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_DEFAULT_ACTIVITY, |player, _| {
            default_activity::refresh(&mut player.player, &package, now)?;
            mission::refresh_default_activity_missions(&mut player.player, &package, now)?;
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn default_activity_shop_info(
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
        let shop = serde_json::to_vec(&shop)
            .map_err(|error| ShardError::internal(error.to_string()))?;
        Self::tower_bytes(response::default_activity_shop_info_body(&shop))
    }

    pub(super) fn default_activity_exchange_shop(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        good_id: &str,
        count: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_DEFAULT_ACTIVITY, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("活动内容包不可用"))?;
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
            let item = serde_json::to_vec(&item)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            let delta = player.take_delta_part();
            Self::tower_bytes(response::default_activity_exchange_shop_body(
                &item,
                delta.as_bytes(),
            ))
        })
    }
}
