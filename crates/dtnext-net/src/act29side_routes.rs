use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act29SideCommand, ShardRequest};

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

    let (act_id, command) = match handler {
        Handler::Act29sideStartMajorInvest => {
            let req = parse!(TuningStartMajorInvestRequest);
            (req.act_id, Act29SideCommand::StartMajorInvest)
        }
        Handler::Act29sideSyncthesize => {
            let req = parse!(TuningProductMusicRequest);
            (
                req.act_id,
                Act29SideCommand::Synthesise {
                    fragments: req.fragments,
                    orche_id: req.orche_id,
                },
            )
        }
        Handler::Act29sideCommitMelody => {
            let req = parse!(TuningChatCommitRequest);
            (
                req.act_id,
                Act29SideCommand::CommitMelody {
                    melody_id: req.melody_id,
                    npc: req.npc,
                },
            )
        }
        _ => unreachable!("non-act29side handler {handler:?}"),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Act29Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        act_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
