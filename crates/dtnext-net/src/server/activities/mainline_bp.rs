use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{Handler, request};
use dtnext_clock::Clock;
use dtnext_shard::{MainlineBpClaim, ShardRequest};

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
    let (activity_id, claim) = match handler {
        Handler::MainlineBpRewardMilestone => {
            let Ok(req) = request::MainlineBpRewardMilestoneRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.activity_id,
                MainlineBpClaim::Milestone(req.milestone_id),
            )
        }
        Handler::MainlineBpRewardAll => {
            let Ok(req) = request::MainlineBpRewardAllRequest::parse(body) else {
                return Ok(bad_request());
            };
            (req.activity_id, MainlineBpClaim::All(req.inf_milestone_cnt))
        }
        Handler::MainlineBpRewardInf => {
            let Ok(req) = request::MainlineBpRewardInfRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.activity_id,
                MainlineBpClaim::Infinite(req.inf_milestone_cnt),
            )
        }
        _ => unreachable!("non-mainline-bp handler {handler:?}"),
    };
    let now = clock.server_time_seconds();
    let out = send_to_shard(state, uid, |reply| ShardRequest::MainlineBp {
        uid: uid.to_owned(),
        now,
        activity_id,
        claim,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
