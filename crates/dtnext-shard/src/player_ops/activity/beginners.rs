mod act5d0 {
    use dtnext_rules::act5d0;

    use crate::{persist, response, ShardError, ShardWorker};

    impl ShardWorker {
        pub(crate) fn refresh_act5d0(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
            self.refresh_activity_if_needed(
                uid,
                now,
                persist::OP_ACT5D0,
                |state, package, now| {
                    dtnext_rules::act5d0::edition_at(package, now, true).is_some()
                        || dtnext_rules::act5d0::retro_open(state)
                },
                dtnext_rules::act5d0::refresh,
            )
        }
    }

    activity_operation! {
        Act5D0ClaimReward { activity_id: String, reward_id: String }
        [OP_ACT5D0, "活动内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let reward_id = reward_id.as_str();
            let reward =
                act5d0::claim_milestone(&mut player.player, package, now, activity_id, reward_id)?;
            let reward = serde_json::to_vec(&reward)?;
            let delta = player.take_delta_part();
            Ok(response::act5d0_get_reward_body(&reward, delta.as_bytes()))
        }
    }
}

mod act9d0 {
    use dtnext_rules::act9d0;

    use crate::response;

    activity_operation! {
        Act9D0ReadNews { activity_id: String, news_ids: Vec<String> }
        [OP_ACT9D0, "活动内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let news_ids = news_ids.as_slice();
            act9d0::read_news(&mut player.player, package, now, activity_id, news_ids)?;
            let delta = player.take_delta_part();
            Ok(response::type_act9d0_read_news_body(delta.as_bytes()))
        }
    }
}

mod act_dp {
    use super::ActDpCommand;
    use crate::activities::push;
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
}
