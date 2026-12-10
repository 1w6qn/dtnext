use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{FootballCommand, ShardRequest};

use crate::server::{bad_request, send_to_shard, shard_reply, start_battle_assist};
use crate::state::ServerState;

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let (activity_id, command) = match handler {
        Handler::ActivityFootballBattleStart => {
            let Ok(req) = request::FootballBattleStartRequest::parse(body) else {
                return Ok(bad_request());
            };
            let assist_friend = start_battle_assist(&req.assist_friend);
            if !req.assist_friend.is_null() && assist_friend.is_none() {
                return Ok(bad_request());
            }
            (
                req.activity_id,
                FootballCommand::Start {
                    stage_id: req.stage_id,
                    squad: req.squad,
                    assist_friend,
                },
            )
        }
        Handler::ActivityFootballBattleFinish => {
            let Ok(req) = request::FootballBattleFinishRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.activity_id,
                FootballCommand::Finish {
                    data: req.data,
                    battle_data: req.battle_data,
                },
            )
        }
        _ => unreachable!("non-football handler {handler:?}"),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Football {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
