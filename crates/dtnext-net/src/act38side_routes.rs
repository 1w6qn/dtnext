use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act38SideCommand, ShardRequest};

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
        Handler::Act38sideGetInfo => (
            parse!(FireworkPuzzleGetInfoRequest).activity_id,
            Act38SideCommand::GetInfo,
        ),
        Handler::Act38sideCompletePuzzle => {
            let req = parse!(FireworkCompletePuzzleRequest);
            let Ok(solution) = serde_json::from_value(req.solution_list) else {
                return Ok(bad_request());
            };
            (
                req.activity_id,
                Act38SideCommand::CompletePuzzle {
                    puzzle_id: req.puzzle_id,
                    solution,
                },
            )
        }
        Handler::Act38sideUseHint => {
            let req = parse!(FireworkUseHintRequest);
            let Ok(solution) = serde_json::from_value(req.solution_list) else {
                return Ok(bad_request());
            };
            (
                req.activity_id,
                Act38SideCommand::UseHint {
                    puzzle_id: req.puzzle_id,
                    solution,
                },
            )
        }
        _ => unreachable!("non-act38side handler {handler:?}"),
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::Act38Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
