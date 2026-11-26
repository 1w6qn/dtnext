use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_shard::{ShardRequest, TeamQuestCommand};
use http_body_util::Full;
use hyper::Response;

use super::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(super) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    now: i64,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let (activity_id, command) = match handler {
        Handler::TeamQuestRefreshInfo => {
            let Ok(req) = request::TeamQuestRefreshInfoRequest::parse(body) else {
                return Ok(bad_request());
            };
            (req.activity_id, TeamQuestCommand::Refresh)
        }
        Handler::TeamQuestConfirmMissionList => {
            let Ok(req) = request::TeamQuestConfirmMissionListRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.activity_id,
                TeamQuestCommand::Confirm {
                    mission_ids: req.mission_ids,
                },
            )
        }
        Handler::TeamQuestJoinTeam => {
            let Ok(req) = request::TeamQuestJoinTeamRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.activity_id,
                TeamQuestCommand::Join {
                    team_id: req.team_id,
                },
            )
        }
        Handler::TeamQuestLeaveTeam => {
            let Ok(req) = request::TeamQuestLeaveTeamRequest::parse(body) else {
                return Ok(bad_request());
            };
            (
                req.activity_id,
                TeamQuestCommand::Leave {
                    operate: req.operate,
                },
            )
        }
        _ => unreachable!("non-TEAM_QUEST handler {handler:?}"),
    };
    Ok(send(state, uid, now, &activity_id, command, status).await)
}

pub(super) fn invite_activity<'a>(
    state: &ServerState,
    kind: Option<&str>,
    id: Option<&'a str>,
) -> Option<&'a str> {
    // PlayerInviteType.ACTIVITY 的原生序列化值为 ACTIVITY，枚举数值为 0。
    if matches!(kind, Some("ACTIVITY" | "0")) {
        return id.filter(|id| state.is_team_quest(id));
    }
    None
}

pub(super) async fn send(
    state: &ServerState,
    uid: &str,
    now: i64,
    activity_id: &str,
    command: TeamQuestCommand,
    status: u16,
) -> Response<Full<Bytes>> {
    let out = send_to_shard(state, uid, |reply| ShardRequest::TeamQuest {
        uid: uid.to_owned(),
        now,
        activity_id: activity_id.to_owned(),
        command,
        reply,
    })
    .await;
    shard_reply(out, status)
}
