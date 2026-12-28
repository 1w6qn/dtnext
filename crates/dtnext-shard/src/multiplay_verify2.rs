use dtnext_rules::multiplay_verify2::{self, Action};
use super::commit::MULTIPLAYER_RECEIPT;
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
        let request = self.request(uid, now, persist::OP_MULTIPLAY_VERIFY2);
        match action {
            Action::ClaimMilestone => request.commit_events(apply),
            Action::BattleFinish | Action::RecordOutcome => {
                request.durability(MULTIPLAYER_RECEIPT).commit_action(apply)
            }
            _ => request.commit_action(apply),
        }
    }
}
