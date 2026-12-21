use super::Act42SideCommand;
use dtnext_rules::act42side::{self, Action};

use crate::{ShardError, response};

activity_operation! {
    Act42Side { activity_id: String, command: Act42SideCommand }
    [OP_ACT42SIDE, "制铳师之夜内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let action = match &command {
            Act42SideCommand::GetDailyRewards => Action::GetDailyRewards,
            Act42SideCommand::GetDailyTrustedItem => Action::GetDailyTrustedItem,
            Act42SideCommand::AcceptTask { task_id } => Action::AcceptTask(task_id),
            Act42SideCommand::ConfirmTask { task_id } => Action::ConfirmTask(task_id),
        };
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
                let push = crate::activities::push::encode(out.push)?;
                response::act42side_confirm_task_body(
                    &rewards,
                    push.as_deref(),
                    delta.as_bytes(),
                )
            }
        };
        Ok(bytes)
    }
}
