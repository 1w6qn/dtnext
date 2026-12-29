use dtnext_rules::multiplay_verify2::{self, Action};
use crate::commit::MULTIPLAYER_RECEIPT;
use serde_json::Value;

use crate::{ShardError, ShardResult, ShardWorker, persist};

impl ShardWorker {
    pub(crate) fn multiplay_verify2_command(
        &mut self,
        uid: &str,
        now: i64,
        action: Action,
        args: &Value,
    ) -> ShardResult {
        let apply =
            |player: &mut crate::PlayerWorker, package: Option<&dtnext_data::Package>| {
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
                let with_delta = !matches!(action, Action::RecordOutcome | Action::QueryMatch);
                player.multiplay_reply(&response, with_delta)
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
