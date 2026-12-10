use crate::bindings::PlayerResponse;
use crate::server::{bad_request, start_battle_assist, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::arcade::ArcadeCommand;
use dtnext_shard::player_ops::side_story::Act12SideCommand;

pub(crate) async fn activity_arcade_battle_start(
    ctx: PostContext<'_>,
    req: request::ArcadeStartBattleRequest,
) -> PlayerResponse {
    let assist_friend = start_battle_assist(&req.assist_friend);
    if !req.assist_friend.is_null() && assist_friend.is_none() {
        return bad_request();
    }
    ctx.player()
        .execute(ArcadeCommand::Start {
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad: req.squad,
            assist_friend,
        })
        .await
}

pub(crate) async fn activity_arcade_battle_finish(
    ctx: PostContext<'_>,
    req: request::ArcadeFinishBattleRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(ArcadeCommand::Finish {
            activity_id: req.activity_id,
            data: req.data,
            battle_data: req.battle_data,
        })
        .await
}

pub(crate) async fn activity_reward_milestone(
    ctx: PostContext<'_>,
    req: request::ActivityRewardMilestoneRequest,
) -> PlayerResponse {
    claim(ctx, req.activity_id, Some(req.milestone_id)).await
}

pub(crate) async fn activity_reward_all_milestone(
    ctx: PostContext<'_>,
    req: request::ActivityRewardAllMilestoneRequest,
) -> PlayerResponse {
    claim(ctx, req.activity_id, None).await
}

async fn claim(
    ctx: PostContext<'_>,
    activity_id: String,
    milestone_id: Option<String>,
) -> PlayerResponse {
    if matches!(activity_id.as_str(), "act12side" | "act12sre") {
        return ctx
            .player()
            .execute(Act12SideCommand::ClaimMilestone { activity_id, milestone_id })
            .await;
    }
    ctx.player().execute(ArcadeCommand::Claim { activity_id, milestone_id }).await
}
