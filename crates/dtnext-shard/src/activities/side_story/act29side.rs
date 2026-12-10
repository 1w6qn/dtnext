use crate::player_ops::side_story::Act29SideCommand;
use dtnext_rules::act29side;
use serde_json::json;

use crate::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(crate) fn refresh_act29side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT29SIDE, act29side::refresh)
    }

    pub(crate) fn act29side_command(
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
            Self::tower_bytes(crate::activities::push::attach(
                &mut player.player, bytes, |path| path == "act29sideUnlockToken",
            )?)
        })
    }
}

pub(crate) fn with_unlock_push(
    push: Option<Vec<u8>>,
    act_id: Option<&str>,
) -> Result<Option<Vec<u8>>, ShardError> {
    let Some(act_id) = act_id else {
        return Ok(push);
    };
    crate::activities::push::append_encoded(
        push,
        [json!({"path": "act29sideUnlockSystem", "payload": {"actId": act_id}})],
    )
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
