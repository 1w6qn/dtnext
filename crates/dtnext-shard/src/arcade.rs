use crate::player_ops::arcade::ArcadeCommand;
use crate::player_ops::boss_rush::BossRushCommand;
use crate::player_ops::football::FootballCommand;
use dtnext_rules::{act27side, act35side, act44side, act_dp, arcade, boss_rush, enemy_duel, football, vec_break};
use serde_json::json;

use super::{ShardError, ShardResult, ShardWorker, persist, response};

const MISSING_CONTENT: &str = "视相博物馆活动内容包不可用";

impl ShardWorker {
    pub(super) fn refresh_arcade(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ARCADE, arcade::refresh)
    }

    pub(super) fn arcade_command(
        &mut self,
        uid: &str,
        now: i64,
        command: ArcadeCommand,
    ) -> ShardResult {
        match command {
            ArcadeCommand::Claim { activity_id, milestone_id } => {
                self.claim_activity_milestone(uid, now, &activity_id, milestone_id)
            }
            ArcadeCommand::Start { activity_id, stage_id, squad, assist_friend } => {
                self.commit_package_request(uid, now, persist::OP_ARCADE, MISSING_CONTENT, |player, package| {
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
                    Ok(response::activity_arcade_battle_start_body(
                        0,
                        &serde_json::to_vec(&battle_id)?,
                        0,
                        0,
                        false,
                        false,
                        delta.as_bytes(),
                    ))
                })
            }
            ArcadeCommand::Finish { activity_id, data, battle_data } => {
                self.commit_package_request(uid, now, persist::OP_ARCADE, MISSING_CONTENT, |player, package| {
                    let finish = arcade::finish(
                        &mut player.player,
                        package,
                        now,
                        &activity_id,
                        &data,
                        &battle_data,
                    )?;
                    let delta = player.take_delta_part();
                    Ok(response::activity_arcade_battle_finish_body(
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
                        &serde_json::to_vec(&finish.unlock_badges)?,
                        delta.as_bytes(),
                    ))
                })
            }
        }
    }

    fn claim_activity_milestone(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        milestone_id: Option<String>,
    ) -> ShardResult {
        if dtnext_rules::autochess::data::is_legacy_activity(activity_id) {
            return self.autochess_season_claim(uid, now, activity_id, milestone_id.as_deref());
        }
        if activity_id == dtnext_rules::autochess_verify1::ID {
            return self.autochess_verify1_claim(uid, now, milestone_id.as_deref());
        }
        if activity_id == dtnext_rules::multiplay_verify2::ID {
            return self.multiplay_verify2_command(
                uid, now, dtnext_rules::multiplay_verify2::Action::ClaimMilestone,
                &json!({"activityId":activity_id,"milestoneId":milestone_id}),
            );
        }
        if dtnext_rules::halfidle::is_activity(activity_id) {
            return self.halfidle_claim(uid, now, milestone_id.as_deref());
        }
        if self.resources.team_quest_contents.contains_key(activity_id) {
            return self.team_quest_command(
                uid, now, activity_id,
                crate::player_ops::team_quest::TeamQuestCommand::Claim { milestone_id },
            );
        }

        let claim_all = milestone_id.is_none();
        if let Some(package) = self.resources.package.as_deref() {
            if football::is_activity(package, activity_id) {
                return self.football_command(uid, now, activity_id, FootballCommand::ClaimMilestone { milestone_id });
            }
            if boss_rush::is_activity(package, activity_id) {
                return self.boss_rush_command(uid, now, activity_id, BossRushCommand::ClaimMilestone { milestone_id });
            }
            if enemy_duel::is_activity(package, activity_id) {
                let (action, args) = match milestone_id {
                    Some(id) => ("claimMilestone", json!({"activityId": activity_id, "milestoneId": id})),
                    None => ("claimAllMilestones", json!({"activityId": activity_id})),
                };
                return self.enemy_duel_command(uid, now, action, &args);
            }
            let milestone = milestone_id.as_deref();
            if let Some(version) = vec_break::claim_version(package, activity_id) {
                let operation = super::vec_break::operation(version);
                return self.commit_package_request(uid, now, operation, MISSING_CONTENT, |player, package| {
                    let claim = vec_break::claim(&mut player.player, package, now, activity_id, milestone)?;
                    player.milestone_body(claim_all, &claim.milestones, &claim.items, &claim.medals)
                });
            }
            if act_dp::is_activity(package, activity_id) {
                return self.commit_package_request(uid, now, persist::OP_ACT_DP, MISSING_CONTENT, |player, package| {
                    let claim = act_dp::claim(&mut player.player, package, now, activity_id, milestone)?;
                    player.milestone_body(claim_all, &claim.milestones, &claim.items, &[])
                });
            }
            if act35side::is_activity(package, activity_id) {
                return self.commit_package_request(uid, now, persist::OP_ACT35SIDE, MISSING_CONTENT, |player, package| {
                    let claim = act35side::claim(&mut player.player, package, now, activity_id, milestone)?;
                    player.milestone_body(claim_all, &claim.milestone_list, &claim.items, &[])
                });
            }
            if act44side::is_activity(package, activity_id) {
                return self.commit_package_request(uid, now, persist::OP_ACT44SIDE, MISSING_CONTENT, |player, package| {
                    let claim = act44side::claim(&mut player.player, package, now, activity_id, milestone)?;
                    player.milestone_body(claim_all, &claim.milestone_list, &claim.items, &[])
                });
            }
        }
        if act27side::is_activity(activity_id) {
            return self.commit_package_request(uid, now, persist::OP_ACT27SIDE, MISSING_CONTENT, |player, package| {
                let claim = act27side::claim(&mut player.player, package, now, activity_id, milestone_id.as_deref())?;
                player.milestone_body(claim_all, &claim.milestone_list, &claim.items, &[])
            });
        }
        self.commit_package_request(uid, now, persist::OP_ARCADE, MISSING_CONTENT, |player, package| {
            let milestones = milestone_id.as_ref().map(std::slice::from_ref);
            let claim = arcade::claim(&mut player.player, package, now, activity_id, milestones)?;
            player.milestone_body(claim_all, &claim.milestone_list, &claim.items, &[])
        })
    }
}
