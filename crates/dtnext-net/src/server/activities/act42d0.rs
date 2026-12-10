use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{Act42D0Command, ShardRequest};
use http_body_util::Full;
use hyper::Response;

use crate::server::{bad_request, resolve_assist_snapshot, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let (activity_id, mut command) = match handler {
        Handler::Act42d0BattleStart => {
            let Ok(req) = request::Act42D0NormalBattleStartRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.act_id,
                Act42D0Command::Start {
                    stage_id: req.stage_id,
                    challenge: false,
                    buffs: req.buffs.unwrap_or_default(),
                    squad: req.squad,
                    assist_friend: req.assist_friend,
                },
            )
        }
        Handler::Act42d0ChallengeStart => {
            let Ok(req) = request::Act42D0ChallengeBattleStartRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.act_id,
                Act42D0Command::Start {
                    stage_id: req.stage_id,
                    challenge: true,
                    buffs: Vec::new(),
                    squad: req.squad,
                    assist_friend: req.assist_friend,
                },
            )
        }
        Handler::Act42d0BattleFinish => {
            let Ok(req) = request::Act42D0NormalBattleFinishRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.act_id,
                Act42D0Command::Finish {
                    challenge: false,
                    data: req.data,
                    battle_data: req.battle_data,
                },
            )
        }
        Handler::Act42d0ChallengeFinish => {
            let Ok(req) = request::Act42D0ChallengeBattleFinishRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.act_id,
                Act42D0Command::Finish {
                    challenge: true,
                    data: req.data,
                    battle_data: req.battle_data,
                },
            )
        }
        Handler::Act42d0RecvMilestone => {
            let Ok(req) = request::Act42D0RecvMilestoneRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.act_id,
                Act42D0Command::Claim {
                    milestones: req.milestones,
                },
            )
        }
        _ => unreachable!("non-ACT42D0 handler {handler:?}"),
    };
    match &mut command {
        Act42D0Command::Start {
            squad,
            assist_friend,
            ..
        } => {
            if !squad.is_null() && !squad.is_object() {
                return Ok(bad_request());
            }
            *assist_friend = match resolve_assist_snapshot(state, uid, assist_friend).await {
                Ok(snapshot) => snapshot,
                Err(response) => return Ok(response),
            };
        }
        Act42D0Command::Finish { battle_data, .. } if !battle_data.is_object() => {
            return Ok(bad_request());
        }
        _ => {}
    }
    let out = send_to_shard(state, uid, |reply| ShardRequest::Act42D0 {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
