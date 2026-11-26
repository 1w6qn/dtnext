use dtnext_rules::act_dp;
use serde_json::{json, to_vec};

use super::{
    persist, random_battle_id, response, ActDpCommand, ShardError, ShardResult, ShardWorker,
};

impl ShardWorker {
    pub(super) fn refresh_act_dp(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT_DP, |player, package| {
            if let Some(package) = package {
                act_dp::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act_dp_command(
        &mut self,
        uid: &str,
        now: i64,
        command: ActDpCommand,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT_DP, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("逐影集趣内容包不可用"))?;
            let state = &mut player.player;
            let bytes = match command {
                ActDpCommand::Start {
                    stage_id,
                    squad,
                    assist_friend,
                } => {
                    let battle_id = random_battle_id();
                    act_dp::start(
                        state,
                        package,
                        now,
                        act_dp::Start {
                            battle_id: &battle_id,
                            stage_id: &stage_id,
                            squad: &squad,
                            assist_friend: &assist_friend,
                        },
                    )?;
                    let battle_id = to_vec(&battle_id).map_err(json_error)?;
                    response::act_dp_battle_start_body(
                        0,
                        &battle_id,
                        0,
                        false,
                        false,
                        false,
                        player.take_delta_part().as_bytes(),
                    )
                }
                ActDpCommand::Finish {
                    data,
                    battle_data,
                    one_click_activation,
                    trap_status,
                } => {
                    let outcome = act_dp::finish(
                        state,
                        package,
                        now,
                        act_dp::FinishRequest {
                            data: &data,
                            battle_data: &battle_data,
                            one_click_activation: &one_click_activation,
                            trap_status: &trap_status,
                        },
                    )?;
                    let unlocked = to_vec(&outcome.unlocked_stages).map_err(json_error)?;
                    let mut push = Vec::new();
                    if !outcome.stickers.is_empty() {
                        push.push(json!({
                            "path": "act1dpGainSticker",
                            "payload": {"actId": outcome.activity_id, "stickers": outcome.stickers},
                        }));
                    }
                    if !outcome.medals.is_empty() {
                        push.push(json!({
                            "path": "medalFinish",
                            "payload": {"idList": outcome.medals},
                        }));
                    }
                    let push = (!push.is_empty())
                        .then(|| to_vec(&push))
                        .transpose()
                        .map_err(json_error)?;
                    response::act_dp_battle_finish_body(
                        i64::from(!outcome.accepted),
                        0,
                        b"0",
                        b"0",
                        b"[]",
                        b"[]",
                        b"[]",
                        &unlocked,
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        false,
                        b"{}",
                        outcome.reward_pt,
                        push.as_deref(),
                        player.take_delta_part().as_bytes(),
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
