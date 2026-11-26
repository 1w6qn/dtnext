use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act25SideCommand as Command, ShardRequest};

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
        Handler::Act25sideDailyRefresh => request::Act25sideDailyRefreshRequest::parse(body)
            .map(|req| (req.act_id, Command::DailyRefresh)),
        Handler::Act25sideHarvest => request::Act25sideDailyHarvestRequest::parse(body)
            .map(|req| (req.act_id, Command::Harvest)),
        Handler::Act25sideInvestigate => request::Act25sideResearchRequest::parse(body)
            .map(|req| (req.act_id, Command::Investigate(req.area_id))),
        Handler::Act25sideFinishInvestigation => {
            request::Act25sideFinishInvestigationRequest::parse(body)
                .map(|req| (req.act_id, Command::FinishInvestigation(req.area_id)))
        }
        _ => unreachable!("non-investigation handler {handler:?}"),
    };
    let Ok((edition, command)) = parsed else {
        return Ok(bad_request());
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Act25Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        edition,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
