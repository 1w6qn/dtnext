use super::Act46SideCommand;
use serde_json::json;

use crate::response;
use dtnext_rules::act46side::{self, Action, Outcome};

activity_operation! {
    impl Act46SideCommand
    [OP_ACT46SIDE, "研发部活动内容包不可用"] |player, package, uid, now, command| {
        let (activity_id, action) = match &command {
            Act46SideCommand::StartGame {
                activity_id,
                stage_id,
            } => (activity_id, Action::Start(stage_id)),
            Act46SideCommand::Move { activity_id, index } => (activity_id, Action::Move(*index)),
            Act46SideCommand::Mining { activity_id, index } => (activity_id, Action::Mine(*index)),
            Act46SideCommand::EndRound { activity_id } => (activity_id, Action::EndRound),
            Act46SideCommand::SettleGame { activity_id } => (activity_id, Action::Settle),
        };
        let outcome =
            act46side::apply(&mut player.player, package, now, uid, activity_id, action)?;
        let delta = player.take_delta_part();
        let delta = delta.as_bytes();
        let bytes = match outcome {
            Outcome::Started => response::act46side_start_game_body(delta),
            Outcome::Settled(settlement) => {
                let unlock = settlement.newly_unlocked.map(|stage_id| json!({
                    "path": "act46sideMonoStageUnlock",
                    "payload": {"actId": activity_id, "stageId": stage_id},
                }));
                let push = crate::activities::push::encode(unlock)?;
                response::act46side_settle_game_body(
                    &serde_json::to_vec(&settlement.stage_id)?,
                    &serde_json::to_vec(&settlement.resources)?,
                    settlement.score,
                    settlement.target,
                    settlement.is_high_score,
                    &serde_json::to_vec(&settlement.rewards)?,
                    push.as_deref(),
                    delta,
                )
            }
            Outcome::Turn(event) => {
                let encode_event = match action {
                    Action::Move(_) => response::act46side_move_body,
                    Action::Mine(_) => response::act46side_mining_body,
                    Action::EndRound => response::act46side_end_round_body,
                    _ => unreachable!(),
                };
                encode_event(
                    event.task_progressed,
                    event.combo,
                    &serde_json::to_vec(&event.before_task_ids)?,
                    delta,
                )
            }
        };
        Ok(bytes)
    }
}
