use dtnext_shard::player_ops::team_quest::{TeamQuest, TeamQuestCommand};

use crate::bindings::PlayerResponse;
use crate::server::{send_to_shard, shard_reply, PostContext};
use crate::state::ServerState;

crate::bindings::forward_commands! {
    team_quest;
    [TeamQuest { activity_id, command: TeamQuestCommand }] {
        refresh_info as Refresh, confirm_mission_list as Confirm,
        join_team as Join, leave_team as Leave,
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
