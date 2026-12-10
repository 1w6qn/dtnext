use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, handler::Progression as Handler};
use dtnext_clock::Clock;
use dtnext_shard::player_ops::activity::{
    ActivityMissionClaim, ClaimCollectionRewards, ConfirmActivityMission,
};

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
        Handler::ActivityConfirmMission => {
            let Ok(request) = request::ActivityConfirmMissionRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                request.activity_id,
                ActivityMissionClaim::Single(request.mission_id),
            )
        }
        Handler::ActivityConfirmMissionGroup => {
            let Ok(request) = request::ActivityConfirmMissionGroupRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                request.activity_id,
                ActivityMissionClaim::Group(request.group_id),
            )
        }
        Handler::ActivityConfirmMissionList => {
            let Ok(request) = request::ActivityMissionCheckRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                request.activity_id,
                ActivityMissionClaim::List(request.mission_ids),
            )
        }
        _ => unreachable!("non-activity-mission handler {handler:?}"),
    };
    let now = clock.server_time_seconds();
    let reply = send_to_shard(state, uid, now, ConfirmActivityMission {
        activity_id,
        claim,
    })
    .await;
    Ok(shard_reply(reply, status))
}

pub(in crate::server) async fn claim_collection_rewards(
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let Ok(request) = request::ActivityGetCollectionRewardRequest::parse(body) else {
        return Ok(bad_request());
    };
    let now = clock.server_time_seconds();
    let reply = send_to_shard(state, uid, now, ClaimCollectionRewards {
        activity_id: request.activity_id,
        index: request.index,
    })
    .await;
    Ok(shard_reply(reply, status))
}
