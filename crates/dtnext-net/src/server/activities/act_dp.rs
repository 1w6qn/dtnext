use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{ActDpCommand, ShardRequest};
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
    let command = match handler {
        Handler::ActDpBattleStart => {
            let Ok(req) = request::ActVasebreakerBattleStartRequest::parse(body) else {
                return Ok(bad_request());
            };
            if !req.squad.is_null() && !req.squad.is_object() {
                return Ok(bad_request());
            }
            let assist_friend = match resolve_assist_snapshot(state, uid, &req.assist_friend).await
            {
                Ok(assist_friend) => assist_friend,
                Err(response) => return Ok(response),
            };
            ActDpCommand::Start {
                stage_id: req.stage_id,
                squad: req.squad,
                assist_friend,
            }
        }
        Handler::ActDpBattleFinish => {
            let Ok(req) = request::ActVasebreakerBattleFinishRequest::parse(body) else {
                return Ok(bad_request());
            };
            if !req.battle_data.is_object()
                || !(req.one_click_activation.is_null() || req.one_click_activation.is_object())
                || !(req.trap_status.is_null() || req.trap_status.is_array())
            {
                return Ok(bad_request());
            }
            ActDpCommand::Finish {
                data: req.data,
                battle_data: req.battle_data,
                one_click_activation: req.one_click_activation,
                trap_status: req.trap_status,
            }
        }
        _ => unreachable!("non-ACT_DP handler {handler:?}"),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::ActDp {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
