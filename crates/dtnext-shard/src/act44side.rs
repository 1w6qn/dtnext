use dtnext_rules::act44side::{self, Action};
use serde_json::{json, Value};

use super::{persist, response, Act44SideCommand, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_act44side(
        &mut self,
        uid: &str,
        now: i64,
    ) -> Result<Option<String>, ShardError> {
        let mut opened = None;
        self.commit_user_request_checked(uid, now, persist::OP_ACT44SIDE, |player, package| {
            if let Some(package) = package {
                opened = act44side::refresh(&mut player.player, package, now, None)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(opened)
    }

    pub(super) fn act44side_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: Act44SideCommand,
    ) -> ShardResult {
        let (action, encode): (Action, fn(&[u8]) -> Vec<u8>) = match command {
            Act44SideCommand::StartGame => (Action::Start, response::act44side_start_game_body),
            Act44SideCommand::NextState { state } => {
                (Action::Next(state), response::act44side_next_state_body)
            }
            Act44SideCommand::SelectChoice { index } => (
                Action::Select(index),
                response::act44side_select_choice_body,
            ),
            Act44SideCommand::UseInsight => (Action::Insight, response::act44side_use_insight_body),
        };
        self.commit_user_request_checked(uid, now, persist::OP_ACT44SIDE, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("相谈室·御影活动内容包不可用"))?;
            let version = player.player.version();
            act44side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = if version == player.player.version() {
                player.take_delta_part_with_forced(&[&["activity", "TYPE_ACT44SIDE", activity_id]])
            } else {
                player.take_delta_part()
            };
            Self::tower_bytes(encode(delta.as_bytes()))
        })
    }
}

pub(super) fn with_unlock_push(
    push: Option<Vec<u8>>,
    activity_id: Option<&str>,
) -> Result<Option<Vec<u8>>, ShardError> {
    let Some(act_id) = activity_id else {
        return Ok(push);
    };
    let mut messages: Vec<Value> = push
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(|error| ShardError::internal(error.to_string()))?
        .unwrap_or_default();
    messages.push(json!({"path": "act44sideOuterOpen", "payload": {"actId": act_id}}));
    serde_json::to_vec(&messages)
        .map(Some)
        .map_err(|error| ShardError::internal(error.to_string()))
}
