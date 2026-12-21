use crate::activities::push;
use super::ActDpCommand;
use dtnext_rules::act_dp;
use serde_json::{json, to_vec};

use crate::{random_battle_id, response};

activity_operation! {
    impl ActDpCommand
    [OP_ACT_DP, "逐影集趣内容包不可用"] |player, package, uid, now, command| {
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
                let battle_id = to_vec(&battle_id)?;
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
                let unlocked = to_vec(&outcome.unlocked_stages)?;
                let sticker = (!outcome.stickers.is_empty()).then(|| json!({
                    "path": "act1dpGainSticker",
                    "payload": {"actId": outcome.activity_id, "stickers": outcome.stickers},
                }));
                let push = push::encode(
                    sticker.into_iter().chain(push::medal_finish(&outcome.medals)),
                )?;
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
        Ok(bytes)
    }
}
