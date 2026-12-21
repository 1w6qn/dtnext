use crate::player_ops::football::FootballCommand;
use dtnext_rules::football;
use serde_json::{json, to_vec};
use crate::activities::push;

use super::{
    persist, random_battle_id, response, ShardError, ShardResult, ShardWorker,
};

impl ShardWorker {
    pub(super) fn refresh_football(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT_FOOTBALL, football::refresh)
    }

    pub(super) fn football_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: FootballCommand,
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_ACT_FOOTBALL, "阵地足球内容包不可用", |player, package| {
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
                        &to_vec(&battle_id)?,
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
                    let push = push::append_encoded(None, trap_push.chain(push::medal_finish(&finish.medals)))?;
                    response::activity_football_battle_finish_body(
                        0,
                        0,
                        b"0",
                        b"0",
                        b"[]",
                        &to_vec(&finish.rewards)?,
                        &to_vec(&finish.first_rewards)?,
                        &to_vec(&finish.unlock_stages)?,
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
                    player.milestone_body(milestone_id.is_none(), &claim.milestones, &claim.items, &claim.medals)?
                }
            };
            Ok(bytes)
        })
    }
}
