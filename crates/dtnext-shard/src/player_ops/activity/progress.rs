mod act3d0 {
    use super::Act3D0Command;
    use dtnext_rules::act3d0;

    use crate::{anyhow_to_shard, response, ShardError, ShardReply, ShardResult, ShardWorker};

    impl ShardWorker {
        pub(crate) fn act3d0_gacha_info(
            &mut self,
            uid: &str,
            now: i64,
            activity_id: &str,
        ) -> ShardResult {
            let package = self
                .resources
                .package
                .clone()
                .ok_or_else(|| ShardError::unavailable("火蓝之心内容包不可用"))?;
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let info = act3d0::gacha_info(&mut player.player, &package, now, activity_id)?;
            let info = serde_json::to_vec(&info)?;
            Ok(ShardReply::plain(response::act3d0_get_gacha_info_body(
                &info,
            )))
        }
    }

    activity_operation! {
        Act3D0 { activity_id: String, command: Act3D0Command }
        [OP_ACT3D0, "火蓝之心内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let state = &mut player.player;
            let body = match command {
                Act3D0Command::SelectFaction { faction } => {
                    act3d0::select_faction(state, package, now, activity_id, &faction)?;
                    let delta = player.take_delta_part();
                    response::act3d0_select_faction_body(delta.as_bytes())
                }
                Act3D0Command::ClaimMilestone { reward_id } => {
                    let item =
                        act3d0::claim_milestone(state, package, now, activity_id, &reward_id)?;
                    let item = serde_json::to_vec(&item)?;
                    let delta = player.take_delta_part();
                    response::act3d0_get_milestone_reward_body(&item, delta.as_bytes())
                }
                Act3D0Command::Draw { pool_id, count } => {
                    let outcome = act3d0::draw(
                        state,
                        package,
                        now,
                        activity_id,
                        &pool_id,
                        count,
                        rand::random(),
                    )?;
                    let items = serde_json::to_vec(&outcome.items)?;
                    let unlock = serde_json::to_vec(&outcome.unlock)?;
                    let clues = serde_json::to_vec(&outcome.clues)?;
                    let delta = player.take_delta_part();
                    response::act3d0_gacha_body(&items, &unlock, &clues, delta.as_bytes())
                }
            };
            Ok(body)
        }
    }
}

mod act42d0 {
    use super::Act42D0Command;
    use crate::activities::push;
    use dtnext_rules::act42d0;
    use serde_json::to_vec;

    use crate::{random_battle_id, response};

    activity_operation! {
        Act42D0 { activity_id: String, command: Act42D0Command }
        [OP_ACT42D0, "纷争演绎内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let state = &mut player.player;
            let bytes = match command {
                Act42D0Command::Start {
                    stage_id,
                    challenge,
                    buffs,
                    squad,
                    assist_friend,
                } => {
                    let battle_id = random_battle_id();
                    let started = act42d0::start(
                        state,
                        package,
                        now,
                        act42d0::Start {
                            activity_id,
                            battle_id: &battle_id,
                            stage_id: &stage_id,
                            challenge,
                            buffs: &buffs,
                            squad: &squad,
                            assist_friend: &assist_friend,
                        },
                    )?;
                    let battle_id = to_vec(if started { battle_id.as_str() } else { "" })?;
                    let delta = player.take_delta_part();
                    let reply = if challenge {
                        response::act42d0_challenge_start_body
                    } else {
                        response::act42d0_battle_start_body
                    };
                    reply(i64::from(!started), &battle_id, delta.as_bytes())
                }
                Act42D0Command::Finish {
                    challenge,
                    data,
                    battle_data,
                } => {
                    let out = act42d0::finish(
                        state,
                        package,
                        now,
                        activity_id,
                        challenge,
                        &data,
                        &battle_data,
                    )?;
                    let stage_id = to_vec(&out.stage_id)?;
                    let push = push::encode(out.push)?;
                    let delta = player.take_delta_part();
                    if challenge {
                        response::act42d0_challenge_finish_body(
                            0,
                            0,
                            b"[]",
                            b"[]",
                            b"[]",
                            b"[]",
                            b"[]",
                            b"[]",
                            b"[]",
                            &stage_id,
                            out.progress,
                            out.is_new,
                            out.milestone_got,
                            out.milestone_after,
                            out.finish_ts,
                            push.as_deref(),
                            delta.as_bytes(),
                        )
                    } else {
                        let buffs = to_vec(&out.buffs)?;
                        response::act42d0_battle_finish_body(
                            0,
                            0,
                            b"[]",
                            b"[]",
                            b"[]",
                            b"[]",
                            b"[]",
                            b"[]",
                            b"[]",
                            &stage_id,
                            out.rating,
                            out.is_new,
                            out.milestone_got,
                            out.milestone_after,
                            &buffs,
                            out.finish_ts,
                            push.as_deref(),
                            delta.as_bytes(),
                        )
                    }
                }
                Act42D0Command::Claim { milestones } => {
                    let out = act42d0::claim(state, package, now, activity_id, &milestones)?;
                    let items = to_vec(&out.items)?;
                    let push = push::encode(push::medal_finish(&out.medals))?;
                    response::act42d0_recv_milestone_body(
                        &items,
                        push.as_deref(),
                        player.take_delta_part().as_bytes(),
                    )
                }
            };
            Ok(bytes)
        }
    }
}
