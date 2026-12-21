use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use serde::Deserialize;

use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{Act13Side, Act13SideAction};

#[derive(Deserialize)]
struct SearchReward {
    id: Option<String>,
    #[serde(rename = "type")]
    item_type: Option<String>,
}

pub(crate) async fn daily_mission_random(
    ctx: PostContext<'_>,
    req: request::Act13SideDailyMissionSearchRequest,
) -> PlayerResponse {
    let Ok(reward) = serde_json::from_value::<Option<SearchReward>>(req.reward) else {
        return bad_request();
    };
    let (reward_id, reward_type) =
        reward.map(|reward| (reward.id, reward.item_type)).unwrap_or_default();
    ctx.player()
        .execute(Act13Side {
            activity_id: req.activity_id,
            action: Act13SideAction::Search { org_id: req.org_id, reward_id, reward_type },
        })
        .await
}

crate::bindings::scoped_commands! {
    Act13Side(req) { activity_id: req.activity_id, action } {
        daily_mission_accept: Act13SideDailyMissionAcceptRequest =>
            Act13SideAction::Accept { pool_idx: req.pool_idx };
        daily_mission_cancel: Act13SideDailyMissionCancelRequest =>
            Act13SideAction::Cancel { board_idx: req.board_idx };
        daily_mission_commit: Act13SideDailyMissionCommitRequest =>
            Act13SideAction::CommitDaily { board_idx: req.board_idx };
        daily_mission_replace: Act13SideDailyMissionReplaceRequest =>
            Act13SideAction::Replace { board_idxs: req.board_idxs, pool_idx: req.pool_idx };
        long_mission_commit: Act13SideLongTermMissionCommitRequest =>
            Act13SideAction::CommitLong { mission_id: req.mission_id };
        long_mission_commit_batch: Act13SideLongTermMissionAllCommitRequest =>
            Act13SideAction::CommitGroup { group_id: req.group_id };
        clear_flag: Act13SideClearFlagRequest => Act13SideAction::ClearFlag { flag: req.flag };
    }
}
