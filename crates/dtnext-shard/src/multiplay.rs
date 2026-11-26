use dtnext_rules::multiplay::{self, Action};
use serde_json::Value;

use super::{persist, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_multiplay(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if self.resources.package.is_none() || !multiplay::reward_window_open(now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_MULTIPLAY, |player, package| {
            if let Some(package) = package {
                multiplay::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn multiplay_command(
        &mut self,
        uid: &str,
        now: i64,
        action: Action,
        args: &Value,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_MULTIPLAY, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("缺少多维合作内容包"))?;
            let mut response =
                multiplay::execute(&mut player.player, package, uid, now, action, args)?;
            if matches!(
                action,
                Action::CopySquad
                    | Action::CreateTeam
                    | Action::JoinTeam
                    | Action::SquadFormation
                    | Action::SetSquadName
                    | Action::BattleFinish
                    | Action::StartMatch
                    | Action::UploadClientLog
            ) {
                let delta = serde_json::from_str(&format!("{{{}}}", player.take_delta_part()))
                    .map_err(|error| ShardError::internal(error.to_string()))?;
                response["playerDataDelta"] = delta;
            }
            let bytes = serde_json::to_vec(&response)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            Self::tower_bytes(bytes)
        })
    }
}
