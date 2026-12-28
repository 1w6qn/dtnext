use crate::activities::push;
use crate::response;
use dtnext_rules::football;
use serde_json::to_vec;

pub enum FootballCommand {
    Start {
        stage_id: String,
        squad: serde_json::Value,
        assist_friend: Option<String>,
    },
    Finish {
        data: String,
        battle_data: serde_json::Value,
    },
}

activity_operation! {
    Football { activity_id: String, command: FootballCommand }
    [OP_ACT_FOOTBALL, "阵地足球内容包不可用"] |player, package, uid, now| {
        let activity_id = activity_id.as_str();
        let bytes = match command {
            FootballCommand::Start {
                stage_id,
                squad,
                assist_friend,
            } => player.start_activity_battle(
                response::football_battle_start_body,
                |state, battle_id| football::start(
                    state, package, now, battle_id, activity_id, &stage_id, &squad, assist_friend.as_deref(),
                ),
            )?,
            FootballCommand::Finish { data, battle_data } => {
                let finish = football::finish(
                    &mut player.player, package, now, activity_id, &data, &battle_data,
                )?;
                let trap_push = finish.trap_unlocks.iter().map(|trap| {
                    push::template_trap_unlock(&trap.domain_id, &trap.id, trap.is_first)
                });
                let push = push::encode(trap_push.chain(push::medal_finish(&finish.medals)))?;
                response::football_battle_finish_body(
                    &to_vec(&finish.rewards)?,
                    &to_vec(&finish.first_rewards)?,
                    &to_vec(&finish.unlock_stages)?,
                    finish.enemy_score,
                    finish.self_score,
                    finish.is_new_record,
                    finish.milestone_before,
                    finish.milestone_add,
                    push.as_deref(),
                    player.take_delta_part().as_bytes(),
                )
            }
        };
        Ok(bytes)
    }
}
