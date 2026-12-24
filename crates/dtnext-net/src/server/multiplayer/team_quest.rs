use dtnext_contract::request;
use dtnext_shard::player_ops::team_quest::{TeamQuest, TeamQuestCommand};

use crate::bindings::PlayerResponse;
use crate::server::{send_to_shard, shard_reply, PostContext};
use crate::state::ServerState;

crate::bindings::scoped_commands! {
    TeamQuest(req) { activity_id: req.activity_id, command } {
        refresh_info: TeamQuestRefreshInfoRequest => TeamQuestCommand::Refresh;
        confirm_mission_list: TeamQuestConfirmMissionListRequest =>
            TeamQuestCommand::Confirm { mission_ids: req.mission_ids };
        join_team: TeamQuestJoinTeamRequest => TeamQuestCommand::Join { team_id: req.team_id };
        leave_team: TeamQuestLeaveTeamRequest => TeamQuestCommand::Leave { operate: req.operate };
    }
}

pub(super) async fn send(
    state: &ServerState,
    uid: &str,
    now: i64,
    activity_id: &str,
    command: TeamQuestCommand,
    status: u16,
) -> PlayerResponse {
    let out = send_to_shard(
        state,
        uid,
        now,
        TeamQuest {
            activity_id: activity_id.to_owned(),
            command,
        },
    )
    .await;
    shard_reply(out, status)
}
