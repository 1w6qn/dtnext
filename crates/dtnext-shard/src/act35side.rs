use dtnext_contract::encode::{self, Part};
use dtnext_rules::act35side::{self, Action, Outcome};
use serde_json::{json, Value};

use super::{persist, response, Act35SideCommand, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_act35side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT35SIDE, |player, package| {
            if let Some(package) = package {
                act35side::refresh(&mut player.player, package, now, None)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act35side_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: Act35SideCommand,
    ) -> ShardResult {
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
        self.commit_user_request_checked(uid, now, persist::OP_ACT35SIDE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("宝石铭刻内容包不可用"))?;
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
                    &serde_json::to_vec(&frames).map_err(json_error)?,
                    delta,
                ),
                Outcome::Settled(settlement) => {
                    let push =
                        if settlement.unlocked.is_empty() {
                            None
                        } else {
                            Some(serde_json::to_vec(&[json!({
                            "path": "act35sideUnlockChallenge",
                            "payload": {"actId": activity_id, "unlock": settlement.unlocked},
                        })]).map_err(json_error)?)
                        };
                    response::act35side_settle_body(
                        &serde_json::to_vec(&settlement.challenge_id).map_err(json_error)?,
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
            Self::tower_bytes(body)
        })
    }
}

pub(super) fn with_unlock_push(
    push: Option<Vec<u8>>,
    activity_id: Option<&str>,
) -> Result<Option<Vec<u8>>, ShardError> {
    let Some(activity_id) = activity_id else {
        return Ok(push);
    };
    let mut messages: Vec<Value> = push
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(json_error)?
        .unwrap_or_default();
    messages.push(json!({"path":"act35sideUnlockCarving","payload":{"actId":activity_id}}));
    serde_json::to_vec(&messages).map(Some).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
