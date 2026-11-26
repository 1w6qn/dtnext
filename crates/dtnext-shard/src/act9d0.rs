use dtnext_rules::{act13d5, act9d0};

use super::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_act9d0(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        if !act9d0::needs_refresh(
            &mut self.player_mut(uid).map_err(super::anyhow_to_shard)?.player,
            &package,
            now,
        ) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_ACT9D0, |player, _| {
            act9d0::refresh(&mut player.player, &package, now)?;
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn refresh_act13d5(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT13D5, |player, package| {
            if let Some(package) = package {
                act13d5::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act9d0_read_news(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        news_ids: &[String],
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT9D0, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("活动内容包不可用"))?;
            act9d0::read_news(&mut player.player, package, now, activity_id, news_ids)?;
            let delta = player.take_delta_part();
            Self::tower_bytes(response::type_act9d0_read_news_body(delta.as_bytes()))
        })
    }
}
