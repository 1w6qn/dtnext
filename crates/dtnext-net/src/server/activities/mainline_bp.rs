use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{MainlineBp, MainlineBpClaim};

pub(crate) async fn reward_milestone(
    ctx: PostContext<'_>,
    req: request::MainlineBpRewardMilestoneRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(MainlineBp {
            activity_id: req.activity_id,
            claim: MainlineBpClaim::Milestone(req.milestone_id),
        })
        .await
}

pub(crate) async fn reward_all(
    ctx: PostContext<'_>,
    req: request::MainlineBpRewardAllRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(MainlineBp {
            activity_id: req.activity_id,
            claim: MainlineBpClaim::All(req.inf_milestone_cnt),
        })
        .await
}

pub(crate) async fn reward_inf(
    ctx: PostContext<'_>,
    req: request::MainlineBpRewardInfRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(MainlineBp {
            activity_id: req.activity_id,
            claim: MainlineBpClaim::Infinite(req.inf_milestone_cnt),
        })
        .await
}
