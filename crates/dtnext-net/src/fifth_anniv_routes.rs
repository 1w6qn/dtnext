use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::request;
use dtnext_core::Clock;
use dtnext_shard::ShardRequest;
use http_body_util::Full;
use hyper::Response;
use serde_json::{json, Value};

use super::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

fn decode(path: &str, body: &[u8]) -> Option<Value> {
    Some(match path {
        "/mainline/enterCharVoiceRecord" => {
            let req = request::MissionArchiveClaimEntryRewardRequest::parse(body).ok()?;
            json!({"topicId": req.topic_id})
        }
        "/mainline/confirmCharVoiceRecordReward" => {
            let req = request::MissionArchiveClaimNodeRewardRequest::parse(body).ok()?;
            json!({"topicId": req.topic_id, "nodeId": req.node_id})
        }
        "/explore/confirmMission" => {
            let req = request::ExploreClaimSingleMissionRequest::parse(body).ok()?;
            json!({"id": req.id})
        }
        "/explore/confirmMissionList" => {
            let req = request::ExploreClaimAllMissionRequest::parse(body).ok()?;
            json!({"idList": req.id_list})
        }
        "/explore/selectInitGroup" => {
            let req = request::ExploreSelectInitGroupRequest::parse(body).ok()?;
            json!({"groupId": req.group_id, "heritage": req.heritage})
        }
        "/explore/selectEventChoice" => {
            let req = request::ExploreSelectEventOptionRequest::parse(body).ok()?;
            json!({"index": req.index})
        }
        "/explore/selectTargetChoice" => {
            let req = request::ExploreSelectTargetOptionRequest::parse(body).ok()?;
            json!({"index": req.index})
        }
        "/explore/confirmPassTarget" => {
            request::ExploreConfirmPassTargetRequest::parse(body).ok()?;
            json!({})
        }
        "/explore/settleGame" => {
            request::ExploreSettleGameRequest::parse(body).ok()?;
            json!({})
        }
        "/explore/giveUpGame" => {
            request::ExploreGiveUpGameRequest::parse(body).ok()?;
            json!({})
        }
        _ => return None,
    })
}

pub(super) async fn dispatch(
    state: &ServerState,
    uid: &str,
    path: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let Some(body) = decode(path, body) else {
        return Ok(bad_request());
    };
    let now = clock.server_time_seconds();
    let out = send_to_shard(state, uid, |reply| ShardRequest::FifthAnniv {
        uid: uid.to_owned(),
        now,
        path: path.to_owned(),
        body,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
