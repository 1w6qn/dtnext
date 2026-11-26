use dtnext_rules::arcade;

use super::{persist, response, ArcadeCommand, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_arcade(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ARCADE, |player, package| {
            if let Some(package) = package {
                arcade::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn arcade_command(
        &mut self,
        uid: &str,
        now: i64,
        command: ArcadeCommand,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ARCADE, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::unavailable("视相博物馆活动内容包不可用"))?;
            let bytes = match command {
                ArcadeCommand::Start {
                    activity_id,
                    stage_id,
                    squad,
                    assist_friend,
                } => {
                    let battle_id = arcade::start(
                        &mut player.player,
                        package,
                        now,
                        uid,
                        &activity_id,
                        &stage_id,
                        &squad,
                        assist_friend.as_deref(),
                    )?;
                    let delta = player.take_delta_part();
                    response::activity_arcade_battle_start_body(
                        0,
                        &serde_json::to_vec(&battle_id).map_err(json_error)?,
                        0,
                        0,
                        false,
                        false,
                        delta.as_bytes(),
                    )
                }
                ArcadeCommand::Finish {
                    activity_id,
                    data,
                    battle_data,
                } => {
                    let finish = arcade::finish(
                        &mut player.player,
                        package,
                        now,
                        &activity_id,
                        &data,
                        &battle_data,
                    )?;
                    let delta = player.take_delta_part();
                    response::activity_arcade_battle_finish_body(
                        0,
                        0,
                        b"0",
                        b"0",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        false,
                        finish.score,
                        finish.prev_highest_score,
                        finish.milestone_before,
                        finish.milestone_add,
                        finish.is_milestone_max,
                        &serde_json::to_vec(&finish.unlock_badges).map_err(json_error)?,
                        delta.as_bytes(),
                    )
                }
                ArcadeCommand::Claim {
                    activity_id,
                    milestone_id,
                } => {
                    let claim = arcade::claim(
                        &mut player.player,
                        package,
                        now,
                        &activity_id,
                        milestone_id.as_ref().map(std::slice::from_ref),
                    )?;
                    let items = serde_json::to_vec(&claim.items).map_err(json_error)?;
                    let delta = player.take_delta_part();
                    if milestone_id.is_some() {
                        response::activity_reward_milestone_body(&items, delta.as_bytes())
                    } else {
                        response::activity_reward_all_milestone_body(
                            &serde_json::to_vec(&claim.milestone_list).map_err(json_error)?,
                            &items,
                            delta.as_bytes(),
                        )
                    }
                }
            };
            Self::tower_bytes(bytes)
        })
    }
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
