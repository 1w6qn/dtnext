mod v3;
mod verify2;
use dtnext_rules::multiplay::{self, Action};
use dtnext_store::wal::AppendDurability;
use serde_json::Value;

use crate::{PlayerWorker, ShardError, ShardReply, ShardResult, ShardWorker, persist};

impl PlayerWorker {
    pub(crate) fn multiplay_reply(&mut self, body: &Value, with_delta: bool) -> ShardResult {
        if with_delta {
            ShardReply::json_with_delta(body, &mut self.player, &[], "无效的促融共竞响应")
        } else {
            ShardReply::json(body)
        }
    }
}

impl ShardWorker {
    pub(crate) fn multiplay_command(
        &mut self,
        uid: &str,
        now: i64,
        action: Action,
        args: &Value,
    ) -> ShardResult {
        if matches!(action, Action::GetForbiddenStatus | Action::UploadClientLog) {
            let package = self.resources.package.clone();
            let player = &mut self.player_mut(uid).map_err(crate::anyhow_to_shard)?.player;
            let response = if action == Action::GetForbiddenStatus {
                multiplay::forbidden_status(player, now, package.as_deref(), args)?
            } else {
                multiplay::validate_client_log(player, package.as_deref(), now, args)?
            };
            return ShardReply::json(&response);
        }
        let durability = if action == Action::RecordOutcome {
            crate::commit::MULTIPLAYER_RECEIPT
        } else {
            AppendDurability::Flush
        };
        self.request(uid, now, persist::OP_MULTIPLAY)
            .durability(durability)
            .commit_action(|player, package| {
                let package = package.ok_or_else(|| ShardError::unavailable("缺少多维合作内容包"))?;
                let response =
                    multiplay::execute(&mut player.player, package, uid, now, action, args)?;
                let with_delta = matches!(
                    action,
                    Action::CopySquad
                        | Action::CreateTeam
                        | Action::JoinTeam
                        | Action::SquadFormation
                        | Action::SetSquadName
                        | Action::BattleFinish
                        | Action::StartMatch
                );
                player.multiplay_reply(&response, with_delta)
            })
    }
}
