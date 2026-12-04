use dtnext_rules::{
    RuleError,
    multiplay_v3::{self, Action},
};
use serde_json::Value;
use dtnext_store::wal::AppendDurability;

use super::{ShardError, ShardResult, ShardWorker, persist};

impl ShardWorker {
    pub(super) fn refresh_multiplay_v3(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if self.resources.package.is_none() {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_MULTIPLAY_V3, |player, package| {
            if let Some(package) = package {
                multiplay_v3::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn multiplay_v3_command(
        &mut self,
        uid: &str,
        now: i64,
        action: Action,
        args: &Value,
    ) -> ShardResult {
        let durability = if action == Action::SettleLike {
            if !self.store.as_ref().is_some_and(super::ShardStore::wal_usable) {
                return Err(ShardError::unavailable("促融共竞点赞需要可用的玩家日志"));
            }
            AppendDurability::Sync
        } else {
            AppendDurability::Flush
        };
        self.commit_user_partitions(uid, now, persist::OP_MULTIPLAY_V3, Some(durability), |player, package| {
            let package = package.ok_or_else(|| RuleError::internal("缺少促融共竞内容包"))?;
            let mut response =
                multiplay_v3::execute(&mut player.player, package, uid, now, action, args)?;
            if !matches!(
                action,
                Action::InviteReceive | Action::RecordOutcome
            ) {
                let delta: Value =
                    serde_json::from_str(&format!("{{{}}}", player.take_delta_part()))
                        .map_err(|error| ShardError::internal(error.to_string()))?;
                let fields = response
                    .as_object_mut()
                    .ok_or_else(|| ShardError::internal("无效的促融共竞响应"))?;
                fields.insert("playerDataDelta".into(), delta);
                let push = dtnext_rules::system_push::take_activity(&mut player.player,
                    |path| path == "multiplayerV3NewUnlock")?;
                super::activity_push::merge(&mut response, push)?;
            }
            let bytes = serde_json::to_vec(&response)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            Self::tower_bytes(bytes)
        })
    }
}
