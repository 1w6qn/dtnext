use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{Act3D0Command, ShardRequest};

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

    let now = clock.server_time_seconds();
    let (activity_id, command) = match handler {
        Handler::Act3d0GetGachaInfo => {
            let req = parse!(Act3D0GachaInfoRequest);
            let out = send_to_shard(state, uid, |reply| ShardRequest::Act3D0GachaInfo {
                uid: uid.to_owned(),
                now,
                activity_id: req.activity_id,
                reply,
            })
            .await;
            return Ok(shard_reply(out, status));
        }
        Handler::Act3d0SelectFaction => {
            let req = parse!(Act3D0SelectFactionRequest);
            (
                req.activity_id,
                Act3D0Command::SelectFaction {
                    faction: req.faction,
                },
            )
        }
        Handler::Act3d0GetMilestoneReward => {
            let req = parse!(Act3D0MileStoneRequest);
            (
                req.activity_id,
                Act3D0Command::ClaimMilestone {
                    reward_id: req.reward_id,
                },
            )
        }
        Handler::Act3d0Gacha => {
            let req = parse!(Act3D0GachaRequest);
            (
                req.activity_id,
                Act3D0Command::Draw {
                    pool_id: req.pool_id,
                    count: req.count,
                },
            )
        }
        _ => unreachable!("non-act3d0 handler {handler:?}"),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Act3D0 {
        uid: uid.to_owned(),
        now,
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
