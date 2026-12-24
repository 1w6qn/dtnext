use dtnext_rules::multiplay_verify2::{self, Action};
use dtnext_store::wal::AppendDurability;
use serde_json::Value;

use super::{ShardError, ShardReply, ShardResult, ShardWorker, persist};

impl ShardWorker {
    pub(super) fn multiplay_verify2_command(
        &mut self,
        uid: &str,
        now: i64,
        action: Action,
        args: &Value,
    ) -> ShardResult {
        let apply =
            |player: &mut super::PlayerWorker, package: Option<&dtnext_data::Package>| {
                let package =
                    package.ok_or_else(|| ShardError::unavailable("罗德岛促融共竞内容包不可用"))?;
                let response = multiplay_verify2::execute(
                    &mut player.player,
                    package,
                    uid,
                    now,
                    action,
                    args,
                )?;
                if matches!(action, Action::RecordOutcome | Action::QueryMatch) {
                    ShardReply::json(&response)
                } else {
                    ShardReply::json_with_delta(&response, &mut player.player, &[], "无效的促融共竞响应")
                }
            };
        match action {
            Action::ClaimMilestone => self.commit_event_request(uid, now, persist::OP_MULTIPLAY_VERIFY2, apply),
            Action::BattleFinish | Action::RecordOutcome => self.commit_user_partitions(
                uid, now, persist::OP_MULTIPLAY_VERIFY2, AppendDurability::Sync, apply,
            ),
            _ => self.commit_user_request_checked(uid, now, persist::OP_MULTIPLAY_VERIFY2, apply),
        }
    }
}
