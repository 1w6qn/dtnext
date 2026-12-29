use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::arcade::ArcadeCommand;
use dtnext_shard::player_ops::side_story::Act12SideCommand;

crate::server::bindings::forward_commands! {
    arcade;
    [ArcadeCommand] {
        activity_arcade_battle_start as Start via execute_with_assist_id(assist_friend),
        activity_arcade_battle_finish as Finish,
    }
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
            .execute(Act12SideCommand::ClaimMilestone {
                activity_id,
                milestone_id,
            })
            .await;
    }
    ctx.player()
        .execute(ArcadeCommand::Claim {
            activity_id,
            milestone_id,
        })
        .await
}
