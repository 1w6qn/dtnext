use dtnext_rules::act54side::{self, Action};
use serde_json::Value;

use super::{Act54SideCommand, ShardError, ShardResult, ShardWorker, persist, response};

impl ShardWorker {
    pub(super) fn refresh_act54side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT54SIDE, |player, package| {
            if let Some(package) = package {
                act54side::refresh(&mut player.player, package, now, None)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act54side_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: Act54SideCommand,
    ) -> ShardResult {
        let action = match &command {
            Act54SideCommand::Reading { spread_id } => Action::Reading(spread_id),
            Act54SideCommand::GetFinalReward => Action::GetFinalReward,
        };
        self.commit_user_request_checked(uid, now, persist::OP_ACT54SIDE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("今日答案内容包不可用"))?;
            let outcome = act54side::apply(
                &mut player.player,
                package,
                now,
                activity_id,
                action,
                rand::random(),
            )?;
            let rewards = serde_json::to_vec(&outcome.rewards).map_err(json_error)?;
            let push = with_push(None, outcome.push)?;
            let delta = player.take_delta_part();
            let response = match command {
                Act54SideCommand::Reading { .. } => {
                    response::act54side_reading_body(&rewards, push.as_deref(), delta.as_bytes())
                }
                Act54SideCommand::GetFinalReward => response::act54side_get_final_reward_body(
                    &rewards,
                    push.as_deref(),
                    delta.as_bytes(),
                ),
            };
            Self::tower_bytes(response)
        })
    }
}

pub(super) fn with_push(
    push: Option<Vec<u8>>,
    mut added: Vec<Value>,
) -> Result<Option<Vec<u8>>, ShardError> {
    if added.is_empty() {
        return Ok(push);
    }
    let mut messages: Vec<Value> = push
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(json_error)?
        .unwrap_or_default();
    messages.append(&mut added);
    serde_json::to_vec(&messages).map(Some).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
