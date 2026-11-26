use dtnext_rules::multiplay_verify2::{self, Action};
use serde_json::Value;

use super::{ShardError, ShardResult, ShardWorker, persist};

impl ShardWorker {
    pub(super) fn refresh_multiplay_verify2(
        &mut self,
        uid: &str,
        now: i64,
    ) -> Result<(), ShardError> {
        if !self
            .resources
            .package
            .as_deref()
            .is_some_and(|package| multiplay_verify2::reward_open(package, now))
        {
            return Ok(());
        }
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_MULTIPLAY_VERIFY2,
            |player, package| {
                if let Some(package) = package {
                    multiplay_verify2::refresh(&mut player.player, package, now)?;
                }
                Self::tower_bytes(Vec::new())
            },
        )?;
        Ok(())
    }

    pub(super) fn multiplay_verify2_command(
        &mut self,
        uid: &str,
        now: i64,
        action: Action,
        args: &Value,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_MULTIPLAY_VERIFY2,
            |player, package| {
                let package =
                    package.ok_or_else(|| ShardError::unavailable("罗德岛促融共竞内容包不可用"))?;
                let mut response = multiplay_verify2::execute(
                    &mut player.player,
                    package,
                    uid,
                    now,
                    action,
                    args,
                )?;
                if !matches!(action, Action::RecordOutcome | Action::QueryMatch) {
                    let delta: Value =
                        serde_json::from_str(&format!("{{{}}}", player.take_delta_part()))
                            .map_err(|error| ShardError::internal(error.to_string()))?;
                    response["playerDataDelta"] = delta;
                }
                Self::tower_bytes(
                    serde_json::to_vec(&response)
                        .map_err(|error| ShardError::internal(error.to_string()))?,
                )
            },
        )
    }
}
