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

pub(crate) async fn daily_mission_accept(
    ctx: PostContext<'_>,
    req: request::Act13SideDailyMissionAcceptRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act13Side {
            activity_id: req.activity_id,
            action: Act13SideAction::Accept { pool_idx: req.pool_idx },
        })
        .await
}

pub(crate) async fn daily_mission_cancel(
    ctx: PostContext<'_>,
    req: request::Act13SideDailyMissionCancelRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act13Side {
            activity_id: req.activity_id,
            action: Act13SideAction::Cancel { board_idx: req.board_idx },
        })
        .await
}

pub(crate) async fn daily_mission_commit(
    ctx: PostContext<'_>,
    req: request::Act13SideDailyMissionCommitRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act13Side {
            activity_id: req.activity_id,
            action: Act13SideAction::CommitDaily { board_idx: req.board_idx },
        })
        .await
}

pub(crate) async fn daily_mission_replace(
    ctx: PostContext<'_>,
    req: request::Act13SideDailyMissionReplaceRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act13Side {
            activity_id: req.activity_id,
            action: Act13SideAction::Replace { board_idxs: req.board_idxs, pool_idx: req.pool_idx },
        })
        .await
}

pub(crate) async fn long_mission_commit(
    ctx: PostContext<'_>,
    req: request::Act13SideLongTermMissionCommitRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act13Side {
            activity_id: req.activity_id,
            action: Act13SideAction::CommitLong { mission_id: req.mission_id },
        })
        .await
}

pub(crate) async fn long_mission_commit_batch(
    ctx: PostContext<'_>,
    req: request::Act13SideLongTermMissionAllCommitRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act13Side {
            activity_id: req.activity_id,
            action: Act13SideAction::CommitGroup { group_id: req.group_id },
        })
        .await
}

pub(crate) async fn clear_flag(
    ctx: PostContext<'_>,
    req: request::Act13SideClearFlagRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act13Side {
            activity_id: req.activity_id,
            action: Act13SideAction::ClearFlag { flag: req.flag },
        })
        .await
}
