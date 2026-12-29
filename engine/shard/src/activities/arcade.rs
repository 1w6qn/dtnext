use crate::commit::PlayerRequest;
use crate::player_ops::arcade::ArcadeCommand;
use dtnext_rules::{
    act27side, act35side, act44side, act_dp, arcade, autochess, autochess_verify1, boss_rush,
    enemy_duel, football, halfidle, vec_break,
};
use serde_json::json;

use crate::{Package, PlayerState, RuleError, ShardError, ShardResult, ShardWorker, persist, response};

const MISSING_CONTENT: &str = "视相博物馆活动内容包不可用";

impl PlayerRequest<'_> {
    fn commit_milestone(
        self,
        missing_package: &'static str,
        activity: &str,
        milestone: Option<&str>,
        claim: impl FnOnce(&mut PlayerState, &Package, i64, &str, Option<&str>) -> Result<arcade::Claim, RuleError>,
    ) -> ShardResult {
        let now = self.now();
        self.commit_package(missing_package, |player, package| {
            let claim = claim(&mut player.player, package, now, activity, milestone)?;
            player.milestone_body(milestone.is_none(), &claim.milestones, &claim.items, &claim.medals)
        })
    }
}

impl ShardWorker {
    pub(crate) fn arcade_command(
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
                self.request(uid, now, persist::OP_ARCADE).commit_package(MISSING_CONTENT, |player, package| {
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
                    player.json_delta_reply(&battle_id, response::arcade_activity_arcade_battle_start_body)
                })
            }
            ArcadeCommand::Finish { activity_id, data, battle_data } => {
                self.request(uid, now, persist::OP_ARCADE).commit_package(MISSING_CONTENT, |player, package| {
                    let finish = arcade::finish(
                        &mut player.player,
                        package,
                        now,
                        &activity_id,
                        &data,
                        &battle_data,
                    )?;
                    let delta = player.take_delta_part();
                    Ok(response::arcade_activity_arcade_battle_finish_body(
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
        let milestone = milestone_id.as_deref();
        if autochess::data::is_legacy_activity(activity_id) {
            let data = self.resources.autochess_season.clone()
                .ok_or_else(|| ShardError::unavailable("历史卫戍协议内容目录不可用"))?;
            return self.request(uid, now, persist::OP_AUTOCHESS).commit_milestone(
                "卫戍协议内容包不可用", activity_id, milestone,
                |state, package, now, activity, id| autochess::claim_milestones(state, package, &data, activity, now, id),
            );
        }
        if activity_id == autochess_verify1::ID {
            return self.request(uid, now, persist::OP_AUTOCHESS_VERIFY1).commit_milestone(
                "卫戍协议内容包不可用", activity_id, milestone,
                |state, package, now, _, id| autochess_verify1::claim_milestones(state, package, now, id),
            );
        }
        if activity_id == dtnext_rules::multiplay_verify2::ID {
            return self.multiplay_verify2_command(
                uid, now, dtnext_rules::multiplay_verify2::Action::ClaimMilestone,
                &json!({"activityId":activity_id,"milestoneId":milestone_id}),
            );
        }
        if halfidle::is_activity(activity_id) {
            return self.request(uid, now, persist::OP_HALFIDLE).commit_milestone(
                "次生预案内容包不可用", activity_id, milestone,
                |state, package, now, _, id| halfidle::claim(state, package, now, id),
            );
        }
        if self.resources.team_quest_contents.contains_key(activity_id) {
            return self.team_quest_command(
                uid, now, activity_id,
                crate::player_ops::team_quest::TeamQuestCommand::Claim { milestone_id },
            );
        }

        if let Some(package) = self.resources.package.as_deref() {
            if football::is_activity(package, activity_id) {
                return self.request(uid, now, persist::OP_ACT_FOOTBALL)
                    .commit_milestone("阵地足球内容包不可用", activity_id, milestone, football::claim);
            }
            if boss_rush::is_activity(package, activity_id) {
                return self.request(uid, now, persist::OP_BOSS_RUSH)
                    .commit_milestone("引航者试炼内容包不可用", activity_id, milestone, boss_rush::claim);
            }
            if enemy_duel::is_activity(package, activity_id) {
                let (action, args) = match milestone_id {
                    Some(id) => ("claimMilestone", json!({"activityId": activity_id, "milestoneId": id})),
                    None => ("claimAllMilestones", json!({"activityId": activity_id})),
                };
                return self.enemy_duel_command(uid, now, action, &args);
            }
            if let Some(version) = vec_break::claim_version(package, activity_id) {
                let operation = crate::multiplayer::vec_break::operation(version);
                return self.request(uid, now, operation)
                    .commit_milestone(MISSING_CONTENT, activity_id, milestone, vec_break::claim);
            }
            if act_dp::is_activity(package, activity_id) {
                return self.request(uid, now, persist::OP_ACT_DP)
                    .commit_milestone(MISSING_CONTENT, activity_id, milestone, act_dp::claim);
            }
            if act35side::is_activity(package, activity_id) {
                return self.request(uid, now, persist::OP_ACT35SIDE)
                    .commit_milestone(MISSING_CONTENT, activity_id, milestone, act35side::claim);
            }
            if act44side::is_activity(package, activity_id) {
                return self.request(uid, now, persist::OP_ACT44SIDE)
                    .commit_milestone(MISSING_CONTENT, activity_id, milestone, act44side::claim);
            }
        }
        if act27side::is_activity(activity_id) {
            return self.request(uid, now, persist::OP_ACT27SIDE)
                .commit_milestone(MISSING_CONTENT, activity_id, milestone, act27side::claim);
        }
        self.request(uid, now, persist::OP_ARCADE).commit_milestone(
            MISSING_CONTENT, activity_id, milestone, |state, package, now, activity, _| {
                arcade::claim(state, package, now, activity, milestone_id.as_ref().map(std::slice::from_ref))
            },
        )
    }
}
