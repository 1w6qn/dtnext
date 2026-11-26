use serde_json::{json, Value};

use super::{persist, response, Act46SideCommand, ShardError, ShardResult, ShardWorker};
use dtnext_rules::act46side::{self, Action, Outcome};

impl ShardWorker {
    pub(super) fn refresh_act46side(
        &mut self,
        uid: &str,
        now: i64,
        cleared_stage: Option<&str>,
    ) -> Result<Option<String>, ShardError> {
        let mut opened = None;
        self.commit_user_request_checked(uid, now, persist::OP_ACT46SIDE, |player, package| {
            if let Some(package) = package {
                opened = act46side::refresh(&mut player.player, package, now, cleared_stage)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(opened)
    }

    pub(super) fn act46side_command(
        &mut self,
        uid: &str,
        now: i64,
        command: Act46SideCommand,
    ) -> ShardResult {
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
        self.commit_user_request_checked(uid, now, persist::OP_ACT46SIDE, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("研发部活动内容包不可用"))?;
            let outcome =
                act46side::apply(&mut player.player, package, now, uid, activity_id, action)?;
            let delta = player.take_delta_part();
            let delta = delta.as_bytes();
            let bytes = match outcome {
                Outcome::Started => response::act46side_start_game_body(delta),
                Outcome::Settled(settlement) => {
                    let push = settlement
                        .newly_unlocked
                        .map(|stage_id| {
                            let message = json!({
                                "path": "act46sideMonoStageUnlock",
                                "payload": {"actId": activity_id, "stageId": stage_id},
                            });
                            serde_json::to_vec(&[message]).map_err(json_error)
                        })
                        .transpose()?;
                    response::act46side_settle_game_body(
                        &serde_json::to_vec(&settlement.stage_id).map_err(json_error)?,
                        &serde_json::to_vec(&settlement.resources).map_err(json_error)?,
                        settlement.score,
                        settlement.target,
                        settlement.is_high_score,
                        &serde_json::to_vec(&settlement.rewards).map_err(json_error)?,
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
                        &serde_json::to_vec(&event.before_task_ids).map_err(json_error)?,
                        delta,
                    )
                }
            };
            Self::tower_bytes(bytes)
        })
    }
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}

pub(super) fn with_outer_open_push(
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
    messages.push(json!({"path":"act46sideOuterOpen","payload":{"actId":activity_id}}));
    serde_json::to_vec(&messages).map_err(json_error).map(Some)
}
