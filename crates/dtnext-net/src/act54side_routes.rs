use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act54SideCommand, ShardRequest};

use super::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(super) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let parsed = match handler {
        Handler::Act54sideReading => request::Act54SideDivineRequest::parse(body).map(|req| {
            (
                req.activity_id,
                Act54SideCommand::Reading {
                    spread_id: req.spread_id,
                },
            )
        }),
        Handler::Act54sideGetFinalReward => {
            request::Act54SideGetCollectionRewardRequest::parse(body)
                .map(|req| (req.activity_id, Act54SideCommand::GetFinalReward))
        }
        _ => unreachable!("non-act54side handler {handler:?}"),
    };
    let Ok((activity_id, command)) = parsed else {
        return Ok(bad_request());
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::Act54Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
