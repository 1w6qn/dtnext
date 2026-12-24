use super::Act54SideCommand;
use dtnext_rules::act54side::{self, Action};

use crate::{persist, response, ShardError, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act54side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let resources = self.resources.clone();
        let Some(config) = resources
            .act54side
            .as_ref()
            .filter(|config| config.rewarding(now))
        else {
            return Ok(());
        };
        self.commit_activity_refresh(uid, now, persist::OP_ACT54SIDE, |state, package, now| {
            act54side::refresh_compiled(state, package, now, None, config)
        })
    }
}

activity_operation! {
    Act54Side { activity_id: String, command: Act54SideCommand }
    [OP_ACT54SIDE, "今日答案内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let action = match &command {
            Act54SideCommand::Reading { spread_id } => Action::Reading(spread_id),
            Act54SideCommand::GetFinalReward => Action::GetFinalReward,
        };
        let outcome = act54side::apply(
            &mut player.player,
            package,
            now,
            activity_id,
            action,
            rand::random(),
        )?;
        let rewards = serde_json::to_vec(&outcome.rewards)?;
        let push = crate::activities::push::encode(outcome.push)?;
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
        Ok(response)
    }
}
