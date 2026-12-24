use super::Act35SideCommand;
use dtnext_contract::encode::{self, Part};
use dtnext_rules::act35side::{self, Action, Outcome};
use serde_json::json;

use crate::response;

activity_operation! {
    Act35Side { activity_id: String, command: Act35SideCommand }
    [OP_ACT35SIDE, "宝石铭刻内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let action = match &command {
            Act35SideCommand::Create { challenge_id } => Action::Create(challenge_id),
            Act35SideCommand::ToBuy => Action::ToBuy,
            Act35SideCommand::RefreshShop => Action::RefreshShop,
            Act35SideCommand::BuyCard { slot } => Action::BuyCard(*slot),
            Act35SideCommand::BuySlot => Action::BuySlot,
            Act35SideCommand::ToProcess => Action::ToProcess,
            Act35SideCommand::Process { cards } => Action::Process(cards),
            Act35SideCommand::NextRound => Action::NextRound,
            Act35SideCommand::Settle => Action::Settle,
        };
        let outcome =
            act35side::apply(&mut player.player, package, now, uid, activity_id, action)?;
        let delta = player.take_delta_part();
        let delta = delta.as_bytes();
        let body = match outcome {
            Outcome::Updated => encode::body(&[("playerDataDelta", Part::Delta(delta))]),
            Outcome::Processed {
                score,
                task_finished,
                frames,
            } => response::act35side_process_body(
                score,
                task_finished,
                &serde_json::to_vec(&frames)?,
                delta,
            ),
            Outcome::Settled(settlement) => {
                let unlock = (!settlement.unlocked.is_empty()).then(|| json!({
                    "path": "act35sideUnlockChallenge",
                    "payload": {"actId": activity_id, "unlock": settlement.unlocked},
                }));
                let push = crate::activities::push::encode(unlock)?;
                response::act35side_settle_body(
                    &serde_json::to_vec(&settlement.challenge_id)?,
                    settlement.score,
                    settlement.old_round,
                    settlement.new_round,
                    settlement.point_stage,
                    settlement.point_round,
                    settlement.point_before,
                    settlement.point_after,
                    push.as_deref(),
                    delta,
                )
            }
        };
        Ok(body)
    }
}
