use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{
    ActivityMissionClaim, ClaimCollectionRewards, ConfirmActivityMission,
};

pub(crate) async fn confirm_mission(
    ctx: PostContext<'_>,
    req: request::ActivityConfirmMissionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(ConfirmActivityMission {
            activity_id: req.activity_id,
            claim: ActivityMissionClaim::Single(req.mission_id),
        })
        .await
}

pub(crate) async fn confirm_mission_group(
    ctx: PostContext<'_>,
    req: request::ActivityConfirmMissionGroupRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(ConfirmActivityMission {
            activity_id: req.activity_id,
            claim: ActivityMissionClaim::Group(req.group_id),
        })
        .await
}

pub(crate) async fn confirm_mission_list(
    ctx: PostContext<'_>,
    req: request::ActivityMissionCheckRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(ConfirmActivityMission {
            activity_id: req.activity_id,
            claim: ActivityMissionClaim::List(req.mission_ids),
        })
        .await
}

pub(crate) async fn get_collection_reward(
    ctx: PostContext<'_>,
    req: request::ActivityGetCollectionRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(ClaimCollectionRewards {
            activity_id: req.activity_id,
            index: req.index,
        })
        .await
}
