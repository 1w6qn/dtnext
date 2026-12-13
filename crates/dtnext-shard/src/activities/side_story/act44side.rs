use crate::player_ops::side_story::Act44SideCommand;
use dtnext_rules::act44side::{self, Action};
use serde_json::json;

use crate::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act44side(
        &mut self,
        uid: &str,
        now: i64,
    ) -> Result<(), ShardError> {
        if !self.resources.package.as_deref().is_some_and(|package| act44side::may_refresh(package, now)) {
            return Ok(());
        }
        self.commit_activity_refresh(uid, now, persist::OP_ACT44SIDE, |state, package, now| {
            act44side::refresh(state, package, now, None)
        })
    }

    pub(crate) fn act44side_command(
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
        self.commit_package_request(uid, now, persist::OP_ACT44SIDE, "相谈室·御影活动内容包不可用", |player, package| {
            let version = player.player.version();
            act44side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = if version == player.player.version() {
                player.take_delta_part_with_forced(&[&["activity", "TYPE_ACT44SIDE", activity_id]])
            } else {
                player.take_delta_part()
            };
            crate::activities::push::attach_edition(
                &mut player.player, encode(delta.as_bytes()), activity_id,
                &["act44sideOuterOpen"],
            )
        })
    }
}

pub(crate) fn with_unlock_push(
    push: Option<Vec<u8>>,
    activity_id: Option<&str>,
) -> Result<Option<Vec<u8>>, ShardError> {
    let Some(act_id) = activity_id else {
        return Ok(push);
    };
    crate::activities::push::append_encoded(
        push,
        [json!({"path": "act44sideOuterOpen", "payload": {"actId": act_id}})],
    )
}
