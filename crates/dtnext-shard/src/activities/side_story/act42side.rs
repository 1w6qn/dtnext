use crate::player_ops::side_story::Act42SideCommand;
use dtnext_rules::act42side::{self, Action};

use crate::{ShardError, ShardResult, ShardWorker, persist, response};

impl ShardWorker {
    pub(crate) fn refresh_act42side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT42SIDE, act42side::refresh)
    }

    pub(crate) fn act42side_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: Act42SideCommand,
    ) -> ShardResult {
        let action = match &command {
            Act42SideCommand::GetDailyRewards => Action::GetDailyRewards,
            Act42SideCommand::GetDailyTrustedItem => Action::GetDailyTrustedItem,
            Act42SideCommand::AcceptTask { task_id } => Action::AcceptTask(task_id),
            Act42SideCommand::ConfirmTask { task_id } => Action::ConfirmTask(task_id),
        };
        self.commit_user_request_checked(uid, now, persist::OP_ACT42SIDE, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("制铳师之夜内容包不可用"))?;
            let out = act42side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = if matches!(command, Act42SideCommand::GetDailyTrustedItem) {
                player.take_delta_part_with_forced(&[&[
                    "activity",
                    "TYPE_ACT42SIDE",
                    activity_id,
                    "trustedItem",
                ]])
            } else {
                player.take_delta_part()
            };
            let rewards = serde_json::to_vec(&out.rewards)
                .map_err(|err| ShardError::internal(err.to_string()))?;
            let bytes = match command {
                Act42SideCommand::GetDailyRewards => {
                    response::act42side_get_daily_rewards_body(&rewards, delta.as_bytes())
                }
                Act42SideCommand::GetDailyTrustedItem => {
                    response::act42side_get_daily_trusted_item_body(delta.as_bytes())
                }
                Act42SideCommand::AcceptTask { .. } => {
                    response::act42side_accept_task_body(delta.as_bytes())
                }
                Act42SideCommand::ConfirmTask { .. } => {
                    let push = crate::activities::push::append_encoded(None, out.push)?;
                    response::act42side_confirm_task_body(
                        &rewards,
                        push.as_deref(),
                        delta.as_bytes(),
                    )
                }
            };
            Self::tower_bytes(bytes)
        })
    }
}
