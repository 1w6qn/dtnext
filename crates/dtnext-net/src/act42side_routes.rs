use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act42SideCommand, ShardRequest};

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
    macro_rules! parse {
        ($request:ident) => {{
            let Ok(parsed) = request::$request::parse(body) else {
                return Ok(bad_request());
            };
            parsed
        }};
    }

    let (activity_id, command) = match handler {
        Handler::Act42sideGetDailyRewards => (
            parse!(Act42sideDailyRewardRequest).activity_id,
            Act42SideCommand::GetDailyRewards,
        ),
        Handler::Act42sideGetDailyTrustedItem => (
            parse!(Act42sideTrustTokenRequest).activity_id,
            Act42SideCommand::GetDailyTrustedItem,
        ),
        Handler::Act42sideAcceptTask => {
            let req = parse!(Act42sideAcceptTaskRequest);
            (
                req.activity_id,
                Act42SideCommand::AcceptTask {
                    task_id: req.task_id,
                },
            )
        }
        Handler::Act42sideConfirmTask => {
            let req = parse!(Act42sideSubmitTaskRequest);
            (
                req.activity_id,
                Act42SideCommand::ConfirmTask {
                    task_id: req.task_id,
                },
            )
        }
        _ => unreachable!("non-act42side handler {handler:?}"),
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::Act42Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
