use dtnext_rules::act38side::{self, Action, Outcome};
use serde_json::{json, Value};

use super::{persist, response, Act38SideCommand, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_act38side(
        &mut self,
        uid: &str,
        now: i64,
        cleared_stage: Option<&str>,
    ) -> Result<bool, ShardError> {
        let mut opened = false;
        self.commit_user_request_checked(uid, now, persist::OP_ACT38SIDE, |player, package| {
            if let Some(package) = package {
                opened = act38side::refresh(&mut player.player, package, now, cleared_stage)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(opened)
    }

    pub(super) fn act38side_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: Act38SideCommand,
    ) -> ShardResult {
        let action = match &command {
            Act38SideCommand::GetInfo => Action::GetInfo,
            Act38SideCommand::CompletePuzzle {
                puzzle_id,
                solution,
            } => Action::Complete {
                puzzle_id,
                solution,
            },
            Act38SideCommand::UseHint {
                puzzle_id,
                solution,
            } => Action::Hint {
                puzzle_id,
                solution,
            },
        };
        self.commit_user_request_checked(uid, now, persist::OP_ACT38SIDE, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("烟花筹委会内容包不可用"))?;
            let outcome = act38side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = player.take_delta_part();
            let delta = delta.as_bytes();
            let body = match outcome {
                Outcome::Info {
                    puzzle_data,
                    puzzle_info_map,
                } => response::act38side_get_info_body(
                    &serde_json::to_vec(&puzzle_data).map_err(json_error)?,
                    &serde_json::to_vec(&puzzle_info_map).map_err(json_error)?,
                    delta,
                ),
                Outcome::Completed(rewards) => response::act38side_complete_puzzle_body(
                    &serde_json::to_vec(&rewards).map_err(json_error)?,
                    delta,
                ),
                Outcome::Hint(solution) => response::act38side_use_hint_body(
                    &serde_json::to_vec(&solution).map_err(json_error)?,
                    delta,
                ),
            };
            Self::tower_bytes(body)
        })
    }
}

pub(super) fn with_unlock_push(
    push: Option<Vec<u8>>,
    opened: bool,
) -> Result<Option<Vec<u8>>, ShardError> {
    if !opened {
        return Ok(push);
    }
    let mut messages: Vec<Value> = push
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(json_error)?
        .unwrap_or_default();
    messages.push(json!({"path": "fireworkUnlock", "payload": {}}));
    serde_json::to_vec(&messages).map(Some).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
