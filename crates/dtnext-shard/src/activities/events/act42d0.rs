use crate::player_ops::activity::Act42D0Command;
use dtnext_rules::act42d0;
use serde_json::{json, to_vec};

use crate::{
    ShardError, ShardResult, ShardWorker, persist, random_battle_id, response,
};

impl ShardWorker {
    pub(crate) fn refresh_act42d0(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_ACT42D0, act42d0::refresh)
    }

    pub(crate) fn act42d0_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: Act42D0Command,
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_ACT42D0, "纷争演绎内容包不可用", |player, package| {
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
                    let push = (!out.push.is_empty())
                        .then(|| to_vec(&out.push))
                        .transpose()?;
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
                    let push = (!out.medals.is_empty())
                        .then(|| {
                            to_vec(&[json!({"path":"medalFinish","payload":{"idList":out.medals}})])
                        })
                        .transpose()?;
                    response::act42d0_recv_milestone_body(
                        &items,
                        push.as_deref(),
                        player.take_delta_part().as_bytes(),
                    )
                }
            };
            Ok(bytes)
        })
    }
}
