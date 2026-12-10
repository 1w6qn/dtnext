use crate::player_ops::side_story::Act54SideCommand;
use dtnext_rules::act54side::{self, Action};

use crate::{ShardError, ShardResult, ShardWorker, persist, response};

impl ShardWorker {
    pub(crate) fn refresh_act54side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let resources = self.resources.clone();
        let Some(config) = resources.act54side.as_ref().filter(|config| config.rewarding(now)) else {
            return Ok(());
        };
        self.commit_activity_refresh(uid, now, persist::OP_ACT54SIDE, |state, package, now| {
            act54side::refresh_compiled(state, package, now, None, config)
        })
    }

    pub(crate) fn act54side_command(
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
            let push = crate::activities::push::append_encoded(None, outcome.push)?;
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

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
