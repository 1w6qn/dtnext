use dtnext_rules::football;
use serde_json::{json, to_vec, Value};

use super::{
    persist, random_battle_id, response, FootballCommand, ShardError, ShardResult, ShardWorker,
};

impl ShardWorker {
    pub(super) fn refresh_football(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT_FOOTBALL, |player, package| {
            if let Some(package) = package {
                football::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn football_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: FootballCommand,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT_FOOTBALL, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("阵地足球内容包不可用"))?;
            let state = &mut player.player;
            let bytes = match command {
                FootballCommand::Start {
                    stage_id,
                    squad,
                    assist_friend,
                } => {
                    let battle_id = random_battle_id();
                    football::start(
                        state,
                        package,
                        now,
                        &battle_id,
                        activity_id,
                        &stage_id,
                        &squad,
                        assist_friend.as_deref(),
                    )?;
                    response::activity_football_battle_start_body(
                        0,
                        &to_vec(&battle_id).map_err(json_error)?,
                        0,
                        false,
                        false,
                        false,
                        player.take_delta_part().as_bytes(),
                    )
                }
                FootballCommand::Finish { data, battle_data } => {
                    let finish = football::finish(state, package, now, activity_id, &data, &battle_data)?;
                    let trap_push = finish.trap_unlocks.iter().map(|trap| {
                        json!({
                            "path": "templateTrapUnlock",
                            "payload": {"domainId": trap.domain_id, "trapId": trap.id, "isFirst": trap.is_first},
                        })
                    });
                    let push = encode_push(finish.medals, trap_push.collect())?;
                    response::activity_football_battle_finish_body(
                        0,
                        0,
                        b"0",
                        b"0",
                        b"[]",
                        &to_vec(&finish.rewards).map_err(json_error)?,
                        &to_vec(&finish.first_rewards).map_err(json_error)?,
                        &to_vec(&finish.unlock_stages).map_err(json_error)?,
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        false,
                        b"[]",
                        None,
                        finish.enemy_score,
                        finish.self_score,
                        finish.is_new_record,
                        finish.milestone_before,
                        finish.milestone_add,
                        push.as_deref(),
                        player.take_delta_part().as_bytes(),
                    )
                }
                FootballCommand::ClaimMilestone { milestone_id } => {
                    let claim = football::claim(state, package, now, activity_id, milestone_id.as_deref())?;
                    let items = to_vec(&claim.items).map_err(json_error)?;
                    let push = encode_push(claim.medals, Vec::new())?;
                    let delta = player.take_delta_part();
                    if milestone_id.is_some() {
                        response::activity_reward_milestone_body(&items, push.as_deref(), delta.as_bytes())
                    } else {
                        response::activity_reward_all_milestone_body(
                            &to_vec(&claim.milestones).map_err(json_error)?,
                            &items,
                            push.as_deref(),
                            delta.as_bytes(),
                        )
                    }
                }
            };
            Self::tower_bytes(bytes)
        })
    }
}

fn encode_push(
    medals: Vec<String>,
    mut messages: Vec<Value>,
) -> Result<Option<Vec<u8>>, ShardError> {
    if !medals.is_empty() {
        messages.push(json!({"path": "medalFinish", "payload": {"idList": medals}}));
    }
    (!messages.is_empty())
        .then(|| to_vec(&messages))
        .transpose()
        .map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
