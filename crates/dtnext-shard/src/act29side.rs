use dtnext_rules::act29side;
use serde_json::{json, Value};

use super::{persist, response, Act29SideCommand, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_act29side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT29SIDE, |player, package| {
            if let Some(package) = package {
                act29side::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act29side_command(
        &mut self,
        uid: &str,
        now: i64,
        act_id: &str,
        command: Act29SideCommand,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT29SIDE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("循心觅迹内容包不可用"))?;
            let state = &mut player.player;
            let bytes = match command {
                Act29SideCommand::StartMajorInvest => {
                    act29side::start_major(state, package, now, act_id)?;
                    let delta = player.take_delta_part();
                    response::act29side_start_major_invest_body(delta.as_bytes())
                }
                Act29SideCommand::Synthesise {
                    fragments,
                    orche_id,
                } => {
                    let melody_id = act29side::synthesise(
                        state,
                        package,
                        now,
                        act_id,
                        &fragments,
                        orche_id.as_deref().unwrap_or_default(),
                    )?;
                    let melody_id = serde_json::to_vec(&melody_id).map_err(json_error)?;
                    let delta = player.take_delta_part();
                    response::act29side_syncthesize_body(&melody_id, delta.as_bytes())
                }
                Act29SideCommand::CommitMelody { melody_id, npc } => {
                    let outcome =
                        act29side::commit_melody(state, package, now, act_id, &melody_id, &npc)?;
                    let items = serde_json::to_vec(&outcome.items).map_err(json_error)?;
                    let last_major_npc =
                        serde_json::to_vec(&outcome.last_major_npc).map_err(json_error)?;
                    let daily_answer = outcome
                        .daily_answer
                        .as_ref()
                        .map(serde_json::to_vec)
                        .transpose()
                        .map_err(json_error)?;
                    let answer = outcome
                        .answer
                        .as_ref()
                        .map(serde_json::to_vec)
                        .transpose()
                        .map_err(json_error)?;
                    let delta = player.take_delta_part();
                    response::act29side_commit_melody_body(
                        outcome.is_correct,
                        &items,
                        &last_major_npc,
                        outcome.try_times,
                        outcome.open_rare,
                        daily_answer.as_deref(),
                        answer.as_deref(),
                        delta.as_bytes(),
                    )
                }
            };
            Self::tower_bytes(super::activity_push::attach(
                &mut player.player, bytes, |path| path == "act29sideUnlockToken",
            )?)
        })
    }
}

pub(super) fn with_unlock_push(
    push: Option<Vec<u8>>,
    act_id: Option<&str>,
) -> Result<Option<Vec<u8>>, ShardError> {
    let Some(act_id) = act_id else {
        return Ok(push);
    };
    let mut messages: Vec<Value> = push
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(json_error)?
        .unwrap_or_default();
    messages.push(json!({"path": "act29sideUnlockSystem", "payload": {"actId": act_id}}));
    serde_json::to_vec(&messages).map(Some).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
