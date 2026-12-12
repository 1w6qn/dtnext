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

crate::bindings::player_commands! {
    daily_mission_accept(req: request::Act13SideDailyMissionAcceptRequest) => Act13Side {
        activity_id: req.activity_id,
        action: Act13SideAction::Accept { pool_idx: req.pool_idx },
    };
    daily_mission_cancel(req: request::Act13SideDailyMissionCancelRequest) => Act13Side {
        activity_id: req.activity_id,
        action: Act13SideAction::Cancel { board_idx: req.board_idx },
    };
    daily_mission_commit(req: request::Act13SideDailyMissionCommitRequest) => Act13Side {
        activity_id: req.activity_id,
        action: Act13SideAction::CommitDaily { board_idx: req.board_idx },
    };
    daily_mission_replace(req: request::Act13SideDailyMissionReplaceRequest) => Act13Side {
        activity_id: req.activity_id,
        action: Act13SideAction::Replace { board_idxs: req.board_idxs, pool_idx: req.pool_idx },
    };
    long_mission_commit(req: request::Act13SideLongTermMissionCommitRequest) => Act13Side {
        activity_id: req.activity_id,
        action: Act13SideAction::CommitLong { mission_id: req.mission_id },
    };
    long_mission_commit_batch(req: request::Act13SideLongTermMissionAllCommitRequest) => Act13Side {
        activity_id: req.activity_id,
        action: Act13SideAction::CommitGroup { group_id: req.group_id },
    };
    clear_flag(req: request::Act13SideClearFlagRequest) => Act13Side {
        activity_id: req.activity_id,
        action: Act13SideAction::ClearFlag { flag: req.flag },
    };
}
