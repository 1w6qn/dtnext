use crate::player_ops::boss_rush::BossRushCommand;
use dtnext_rules::boss_rush;
use serde_json::to_vec;
use crate::activities::push;

use super::{
    persist, random_battle_id, response, ShardError, ShardResult, ShardWorker,
};

impl ShardWorker {
    pub(super) fn refresh_boss_rush(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_BOSS_RUSH, boss_rush::refresh)
    }

    pub(super) fn boss_rush_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: BossRushCommand,
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_BOSS_RUSH, "引航者试炼内容包不可用", |player, package| {
            let state = &mut player.player;
            let bytes = match command {
                BossRushCommand::Start {
                    stage_id,
                    team_id,
                    own_slots,
                    assist_friend,
                } => {
                    let battle_id = random_battle_id();
                    boss_rush::start(
                        state,
                        package,
                        now,
                        boss_rush::Start {
                            battle_id: &battle_id,
                            activity_id,
                            stage_id: &stage_id,
                            team_id: &team_id,
                            own_slots: &own_slots,
                            assist: &assist_friend,
                        },
                    )?;
                    response::boss_rush_battle_start_body(
                        0,
                        &to_vec(&battle_id)?,
                        player.take_delta_part().as_bytes(),
                    )
                }
                BossRushCommand::Finish { data, battle_data } => {
                    let out =
                        boss_rush::finish(state, package, now, activity_id, &data, &battle_data)?;
                    let rewards = to_vec(&out.rewards)?;
                    let first_rewards = to_vec(&out.first_rewards)?;
                    let unlocked = to_vec(&out.unlocked_stages)?;
                    let push = push::append_encoded(None, push::medal_finish(&out.medals))?;
                    response::boss_rush_battle_finish_body(
                        i64::from(!out.accepted),
                        0,
                        b"0",
                        b"0",
                        b"[]",
                        &rewards,
                        &first_rewards,
                        &unlocked,
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        false,
                        out.wave,
                        out.milestone_before,
                        out.milestone_add,
                        out.is_milestone_max,
                        out.token_add,
                        out.is_token_max,
                        push.as_deref(),
                        player.take_delta_part().as_bytes(),
                    )
                }
                BossRushCommand::SelectRelic { relic_id } => {
                    boss_rush::select_relic(state, package, now, activity_id, &relic_id)?;
                    response::boss_rush_relic_select_body(player.take_delta_part().as_bytes())
                }
                BossRushCommand::UpgradeRelic { relic_id } => {
                    boss_rush::upgrade_relic(state, package, now, activity_id, &relic_id)?;
                    response::boss_rush_relic_upgrade_body(player.take_delta_part().as_bytes())
                }
                BossRushCommand::ClaimMilestone { milestone_id } => {
                    let claim = boss_rush::claim(
                        state,
                        package,
                        now,
                        activity_id,
                        milestone_id.as_deref(),
                    )?;
                    player.milestone_body(milestone_id.is_none(), &claim.milestones, &claim.items, &[])?
                }
            };
            Ok(bytes)
        })
    }
}
