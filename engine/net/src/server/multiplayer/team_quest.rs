use dtnext_shard::player_ops::team_quest::{TeamQuest, TeamQuestCommand};

use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;

crate::server::bindings::forward_commands! {
    team_quest;
    [TeamQuest { activity_id, command: TeamQuestCommand }] {
        refresh_info as Refresh, confirm_mission_list as Confirm,
        join_team as Join, leave_team as Leave,
    }
}

pub(super) async fn send(
    ctx: &PostContext<'_>,
    activity_id: &str,
    command: TeamQuestCommand,
) -> PlayerResponse {
    ctx.player()
        .execute(TeamQuest {
            activity_id: activity_id.to_owned(),
            command,
        })
        .await
}
