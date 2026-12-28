use crate::activities::push;
use crate::response;
use dtnext_rules::boss_rush;
use serde_json::to_vec;

pub enum BossRushCommand {
    Start {
        stage_id: String,
        team_id: String,
        own_slots: serde_json::Value,
        assist_friend: serde_json::Value,
    },
    Finish {
        data: String,
        battle_data: serde_json::Value,
    },
    SelectRelic {
        relic_id: String,
    },
    UpgradeRelic {
        relic_id: String,
    },
}

activity_operation! {
    BossRush { activity_id: String, command: BossRushCommand }
    [OP_BOSS_RUSH, "引航者试炼内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let bytes = match command {
            BossRushCommand::Start {
                stage_id,
                team_id,
                own_slots,
                assist_friend,
            } => player.start_activity_battle(
                response::boss_rush_battle_start_body,
                |state, battle_id| boss_rush::start(state, package, now, boss_rush::Start {
                    battle_id,
                    activity_id,
                    stage_id: &stage_id,
                    team_id: &team_id,
                    own_slots: &own_slots,
                    assist: &assist_friend,
                }),
            )?,
            BossRushCommand::Finish { data, battle_data } => {
                let out = boss_rush::finish(
                    &mut player.player, package, now, activity_id, &data, &battle_data,
                )?;
                let rewards = to_vec(&out.rewards)?;
                let first_rewards = to_vec(&out.first_rewards)?;
                let unlocked = to_vec(&out.unlocked_stages)?;
                let push = push::encode(push::medal_finish(&out.medals))?;
                response::boss_rush_battle_finish_body(
                    i64::from(!out.accepted),
                    &rewards,
                    &first_rewards,
                    &unlocked,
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
                boss_rush::select_relic(&mut player.player, package, now, activity_id, &relic_id)?;
                response::boss_rush_relic_select_body(player.take_delta_part().as_bytes())
            }
            BossRushCommand::UpgradeRelic { relic_id } => {
                boss_rush::upgrade_relic(&mut player.player, package, now, activity_id, &relic_id)?;
                response::boss_rush_relic_upgrade_body(player.take_delta_part().as_bytes())
            }
        };
        Ok(bytes)
    }
}
