use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act44SideCommand, ShardRequest};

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
        Handler::Act44sideStartGame => (
            parse!(InformantStartGameRequest).activity_id,
            Act44SideCommand::StartGame,
        ),
        Handler::Act44sideNextState => {
            let req = parse!(InformantNextStateRequest);
            (
                req.activity_id,
                Act44SideCommand::NextState { state: req.state },
            )
        }
        Handler::Act44sideSelectChoice => {
            let req = parse!(InformantSelectChoiceRequest);
            (
                req.activity_id,
                Act44SideCommand::SelectChoice { index: req.index },
            )
        }
        Handler::Act44sideUseInsight => (
            parse!(InformantUseInsightRequest).activity_id,
            Act44SideCommand::UseInsight,
        ),
        _ => unreachable!("non-act44side handler {handler:?}"),
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::Act44Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
