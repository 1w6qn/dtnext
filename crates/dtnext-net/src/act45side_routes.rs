use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act45SideAction, ShardRequest};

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
        Handler::Act45sideConfirmChar => request::Act45SideConfirmCharRequest::parse(body)
            .map(|req| (req.activity_id, Act45SideAction::ConfirmChar)),
        Handler::Act45sideConfirmMail => request::Act45SideConfirmMailRequest::parse(body)
            .map(|req| (req.activity_id, Act45SideAction::ConfirmMail)),
        _ => unreachable!("non-act45side handler {handler:?}"),
    };
    let Ok((activity_id, action)) = parsed else {
        return Ok(bad_request());
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Act45Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        action,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
