use dtnext_rules::{act27side, act35side, act44side, act_dp, arcade, boss_rush, enemy_duel, football, vec_break};
use serde_json::json;

use super::{
    persist, response, ArcadeCommand, BossRushCommand, FootballCommand, ShardError, ShardResult,
    ShardWorker,
};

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
        if let ArcadeCommand::Claim { activity_id, milestone_id } = &command {
            if dtnext_rules::autochess::data::is_legacy_activity(activity_id) {
                return self.autochess_season_claim(uid, now, activity_id, milestone_id.as_deref());
            }
            if activity_id == dtnext_rules::autochess_verify1::ID {
                return self.autochess_verify1_claim(uid, now, milestone_id.as_deref());
            }
            if activity_id == dtnext_rules::multiplay_verify2::ID {
                return self.multiplay_verify2_command(
                    uid,
                    now,
                    dtnext_rules::multiplay_verify2::Action::ClaimMilestone,
                    &json!({"activityId":activity_id,"milestoneId":milestone_id}),
                );
            }
            if dtnext_rules::halfidle::is_activity(activity_id) {
                return self.halfidle_claim(uid, now, milestone_id.as_deref());
            }
            if self.resources.team_quest_contents.contains_key(activity_id) {
                return self.team_quest_command(
                    uid,
                    now,
                    activity_id,
                    crate::TeamQuestCommand::Claim { milestone_id: milestone_id.clone() },
                );
            }
            if self.resources.package.as_deref().is_some_and(|package| {
                football::is_activity(package, activity_id)
            }) {
                return self.football_command(
                    uid,
                    now,
                    activity_id,
                    FootballCommand::ClaimMilestone {
                        milestone_id: milestone_id.clone(),
                    },
                );
            }
            if self.resources.package.as_deref().is_some_and(|package| {
                boss_rush::is_activity(package, activity_id)
            }) {
                return self.boss_rush_command(uid, now, activity_id, BossRushCommand::ClaimMilestone {
                    milestone_id: milestone_id.clone(),
                });
            }
            if self.resources.package.as_deref().is_some_and(|package| {
                enemy_duel::is_activity(package, activity_id)
            }) {
                let (action, args) = match milestone_id {
                    Some(id) => ("claimMilestone", json!({"activityId": activity_id, "milestoneId": id})),
                    None => ("claimAllMilestones", json!({"activityId": activity_id})),
                };
                return self.enemy_duel_command(uid, now, action, &args);
            }
        }
        let package = self.resources.package.as_deref();
        let vec_break_version = match &command {
            ArcadeCommand::Claim { activity_id, .. } => {
                package.and_then(|package| vec_break::version(package, activity_id))
            }
            _ => None,
        };
        let operation = vec_break_version.map_or_else(
            || match (&command, package) {
                (ArcadeCommand::Claim { activity_id, .. }, Some(package))
                    if act_dp::is_activity(package, activity_id) => persist::OP_ACT_DP,
                (ArcadeCommand::Claim { activity_id, .. }, Some(package))
                    if act35side::is_activity(package, activity_id) => persist::OP_ACT35SIDE,
                (ArcadeCommand::Claim { activity_id, .. }, Some(package))
                    if act44side::is_activity(package, activity_id) => persist::OP_ACT44SIDE,
                (ArcadeCommand::Claim { activity_id, .. }, _)
                    if act27side::is_activity(activity_id) => persist::OP_ACT27SIDE,
                _ => persist::OP_ARCADE,
            },
            super::vec_break::operation,
        );
        self.commit_user_request_checked(uid, now, operation, |player, package| {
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
                    let mut push = None;
                    let (milestones, items) = if vec_break_version.is_some() {
                        let claim = vec_break::claim(
                            &mut player.player, package, now, &activity_id, milestone_id.as_deref(),
                        )?;
                        if vec_break_version == Some(vec_break::Version::Original)
                            && !claim.medals.is_empty()
                        {
                            push = Some(
                                serde_json::to_vec(&[json!({
                                    "path": "medalFinish",
                                    "payload": {"idList": claim.medals},
                                })])
                                .map_err(json_error)?,
                            );
                        }
                        (claim.milestones, claim.items)
                    } else if operation == persist::OP_ACT_DP {
                        let claim = act_dp::claim(
                            &mut player.player,
                            package,
                            now,
                            &activity_id,
                            milestone_id.as_deref(),
                        )?;
                        (claim.milestones, claim.items)
                    } else if operation == persist::OP_ACT35SIDE {
                        let claim = act35side::claim(
                            &mut player.player,
                            package,
                            now,
                            &activity_id,
                            milestone_id.as_deref(),
                        )?;
                        (claim.milestone_list, claim.items)
                    } else if operation == persist::OP_ACT44SIDE {
                        let claim = act44side::claim(
                            &mut player.player,
                            package,
                            now,
                            &activity_id,
                            milestone_id.as_deref(),
                        )?;
                        (claim.milestone_list, claim.items)
                    } else if operation == persist::OP_ACT27SIDE {
                        let claim = act27side::claim(
                            &mut player.player, package, now, &activity_id, milestone_id.as_deref(),
                        )?;
                        (claim.milestone_list, claim.items)
                    } else {
                        let claim = arcade::claim(
                            &mut player.player,
                            package,
                            now,
                            &activity_id,
                            milestone_id.as_ref().map(std::slice::from_ref),
                        )?;
                        (claim.milestone_list, claim.items)
                    };
                    let items = serde_json::to_vec(&items).map_err(json_error)?;
                    let delta = player.take_delta_part();
                    if milestone_id.is_some() {
                        response::activity_reward_milestone_body(
                            &items,
                            push.as_deref(),
                            delta.as_bytes(),
                        )
                    } else {
                        response::activity_reward_all_milestone_body(
                            &serde_json::to_vec(&milestones).map_err(json_error)?,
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

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
