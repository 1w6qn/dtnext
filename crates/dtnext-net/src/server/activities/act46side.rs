use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{Act46SideCommand, ShardRequest};

use crate::server::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(in crate::server) async fn dispatch(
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

    let command = match handler {
        Handler::Act46sideStartGame => {
            let req = parse!(MonopolyStartGameRequest);
            Act46SideCommand::StartGame {
                activity_id: req.activity_id,
                stage_id: req.stage_id,
            }
        }
        Handler::Act46sideMove => {
            let req = parse!(MonopolyMoveRequest);
            let Ok(index) = i32::try_from(req.index) else {
                return Ok(bad_request());
            };
            Act46SideCommand::Move {
                activity_id: req.activity_id,
                index,
            }
        }
        Handler::Act46sideMining => {
            let req = parse!(MonopolyMiningRequest);
            let Ok(index) = i32::try_from(req.index) else {
                return Ok(bad_request());
            };
            Act46SideCommand::Mining {
                activity_id: req.activity_id,
                index,
            }
        }
        Handler::Act46sideEndRound => Act46SideCommand::EndRound {
            activity_id: parse!(MonopolyEndRoundRequest).activity_id,
        },
        Handler::Act46sideSettleGame => Act46SideCommand::SettleGame {
            activity_id: parse!(MonopolySettleGameRequest).activity_id,
        },
        _ => unreachable!("non-act46side handler {handler:?}"),
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::Act46Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
