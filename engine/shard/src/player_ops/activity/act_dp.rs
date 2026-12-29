use super::ActDpCommand;
use crate::activities::push;
use dtnext_rules::act_dp;
use serde_json::{json, to_vec};

use crate::response;

activity_operation! {
    impl ActDpCommand
    [OP_ACT_DP, "逐影集趣内容包不可用"] |player, package, uid, now, command| {
        let bytes = match command {
            ActDpCommand::Start {
                stage_id,
                squad,
                assist_friend,
            } => player.start_activity_battle(
                response::activity_battle_act_dp_battle_start_body,
                |state, battle_id| act_dp::start(state, package, now, act_dp::Start {
                    battle_id,
                    stage_id: &stage_id,
                    squad: &squad,
                    assist_friend: &assist_friend,
                }),
            )?,
            ActDpCommand::Finish {
                data,
                battle_data,
                one_click_activation,
                trap_status,
            } => {
                let outcome = act_dp::finish(
                    &mut player.player,
                    package,
                    now,
                    act_dp::FinishRequest {
                        data: &data,
                        battle_data: &battle_data,
                        one_click_activation: &one_click_activation,
                        trap_status: &trap_status,
                    },
                )?;
                let unlocked = to_vec(&outcome.unlocked_stages)?;
                let sticker = (!outcome.stickers.is_empty()).then(|| json!({
                    "path": "act1dpGainSticker",
                    "payload": {"actId": outcome.activity_id, "stickers": outcome.stickers},
                }));
                let push = push::encode(
                    sticker.into_iter().chain(push::medal_finish(&outcome.medals)),
                )?;
                response::activity_battle_act_dp_battle_finish_body(
                    i64::from(!outcome.accepted),
                    &unlocked,
                    outcome.reward_pt,
                    push.as_deref(),
                    player.take_delta_part().as_bytes(),
                )
            }
        };
        Ok(bytes)
    }
}
