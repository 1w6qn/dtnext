use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;

use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{Act13SideAction, ShardRequest};

use crate::server::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

#[derive(Deserialize)]
struct SearchReward {
    id: Option<String>,
    #[serde(rename = "type")]
    item_type: Option<String>,
}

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

    let (activity_id, action) = match handler {
        Handler::Act13sideDailyMissionRandom => {
            let req = parse!(Act13SideDailyMissionSearchRequest);
            let Ok(reward) = serde_json::from_value::<Option<SearchReward>>(req.reward) else {
                return Ok(bad_request());
            };
            let (reward_id, reward_type) = reward
                .map(|reward| (reward.id, reward.item_type))
                .unwrap_or_default();
            (
                req.activity_id,
                Act13SideAction::Search {
                    org_id: req.org_id,
                    reward_id,
                    reward_type,
                },
            )
        }
        Handler::Act13sideDailyMissionAccept => {
            let req = parse!(Act13SideDailyMissionAcceptRequest);
            (
                req.activity_id,
                Act13SideAction::Accept {
                    pool_idx: req.pool_idx,
                },
            )
        }
        Handler::Act13sideDailyMissionCancel => {
            let req = parse!(Act13SideDailyMissionCancelRequest);
            (
                req.activity_id,
                Act13SideAction::Cancel {
                    board_idx: req.board_idx,
                },
            )
        }
        Handler::Act13sideDailyMissionCommit => {
            let req = parse!(Act13SideDailyMissionCommitRequest);
            (
                req.activity_id,
                Act13SideAction::CommitDaily {
                    board_idx: req.board_idx,
                },
            )
        }
        Handler::Act13sideDailyMissionReplace => {
            let req = parse!(Act13SideDailyMissionReplaceRequest);
            (
                req.activity_id,
                Act13SideAction::Replace {
                    board_idxs: req.board_idxs,
                    pool_idx: req.pool_idx,
                },
            )
        }
        Handler::Act13sideLongMissionCommit => {
            let req = parse!(Act13SideLongTermMissionCommitRequest);
            (
                req.activity_id,
                Act13SideAction::CommitLong {
                    mission_id: req.mission_id,
                },
            )
        }
        Handler::Act13sideLongMissionCommitBatch => {
            let req = parse!(Act13SideLongTermMissionAllCommitRequest);
            (
                req.activity_id,
                Act13SideAction::CommitGroup {
                    group_id: req.group_id,
                },
            )
        }
        Handler::Act13sideClearFlag => {
            let req = parse!(Act13SideClearFlagRequest);
            (
                req.activity_id,
                Act13SideAction::ClearFlag { flag: req.flag },
            )
        }
        _ => unreachable!("non-act13side handler {handler:?}"),
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::Act13Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        action,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
