use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{Act12SideCommand, ShardRequest};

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
        Handler::ActivityTryGetCharmFirstReward => {
            let req = parse!(GetCharmFirstRewardRequest);
            Act12SideCommand::FirstReward {
                activity_id: req.activity_id,
            }
        }
        Handler::ActivityRecycleCharms => {
            let req = parse!(RecycleCharmsRequest);
            Act12SideCommand::Recycle {
                activity_id: req.activity_id,
            }
        }
        Handler::CharmSetSquad => {
            let req = parse!(CharmSetSquadRequest);
            Act12SideCommand::SetSquad { squad: req.squad }
        }
        _ => unreachable!("non-act12side handler {handler:?}"),
    };
    send_command(state, uid, clock, status, command).await
}

pub(in crate::server) async fn send_command(
    state: &ServerState,
    uid: &str,
    clock: Clock,
    status: u16,
    command: Act12SideCommand,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let out = send_to_shard(state, uid, |reply| ShardRequest::Act12Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
