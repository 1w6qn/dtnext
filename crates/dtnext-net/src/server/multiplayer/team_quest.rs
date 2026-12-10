use bytes::Bytes;
use dtnext_contract::request;
use dtnext_shard::player_ops::team_quest::{TeamQuest, TeamQuestCommand};
use http_body_util::Full;
use hyper::Response;

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(crate) async fn refresh_info(
    ctx: PostContext<'_>,
    req: request::TeamQuestRefreshInfoRequest,
) -> PlayerResponse {
    let command = TeamQuestCommand::Refresh;
    ctx.player()
        .execute(TeamQuest {
            activity_id: req.activity_id,
            command,
        })
        .await
}

pub(crate) async fn confirm_mission_list(
    ctx: PostContext<'_>,
    req: request::TeamQuestConfirmMissionListRequest,
) -> PlayerResponse {
    let command = TeamQuestCommand::Confirm {
        mission_ids: req.mission_ids,
    };
    ctx.player()
        .execute(TeamQuest {
            activity_id: req.activity_id,
            command,
        })
        .await
}

pub(crate) async fn join_team(
    ctx: PostContext<'_>,
    req: request::TeamQuestJoinTeamRequest,
) -> PlayerResponse {
    let command = TeamQuestCommand::Join {
        team_id: req.team_id,
    };
    ctx.player()
        .execute(TeamQuest {
            activity_id: req.activity_id,
            command,
        })
        .await
}

pub(crate) async fn leave_team(
    ctx: PostContext<'_>,
    req: request::TeamQuestLeaveTeamRequest,
) -> PlayerResponse {
    let command = TeamQuestCommand::Leave {
        operate: req.operate,
    };
    ctx.player()
        .execute(TeamQuest {
            activity_id: req.activity_id,
            command,
        })
        .await
}

pub(super) async fn send(
    state: &ServerState,
    uid: &str,
    now: i64,
    activity_id: &str,
    command: TeamQuestCommand,
    status: u16,
) -> Response<Full<Bytes>> {
    let out = send_to_shard(state, uid, now, TeamQuest {
        activity_id: activity_id.to_owned(),
        command,
    })
    .await;
    shard_reply(out, status)
}
