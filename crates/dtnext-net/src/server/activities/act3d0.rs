use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{Act3D0, Act3D0Command, Act3D0GachaInfo};

pub(crate) async fn get_gacha_info(
    ctx: PostContext<'_>,
    req: request::Act3D0GachaInfoRequest,
) -> PlayerResponse {
    ctx.player().execute(Act3D0GachaInfo { activity_id: req.activity_id }).await
}

pub(crate) async fn select_faction(
    ctx: PostContext<'_>,
    req: request::Act3D0SelectFactionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act3D0 {
            activity_id: req.activity_id,
            command: Act3D0Command::SelectFaction { faction: req.faction },
        })
        .await
}

pub(crate) async fn get_milestone_reward(
    ctx: PostContext<'_>,
    req: request::Act3D0MileStoneRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act3D0 {
            activity_id: req.activity_id,
            command: Act3D0Command::ClaimMilestone { reward_id: req.reward_id },
        })
        .await
}

pub(crate) async fn gacha(ctx: PostContext<'_>, req: request::Act3D0GachaRequest) -> PlayerResponse {
    ctx.player()
        .execute(Act3D0 {
            activity_id: req.activity_id,
            command: Act3D0Command::Draw { pool_id: req.pool_id, count: req.count },
        })
        .await
}
