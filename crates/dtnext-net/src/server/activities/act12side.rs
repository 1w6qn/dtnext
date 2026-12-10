use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::Act12SideCommand;

pub(crate) async fn activity_try_get_charm_first_reward(
    ctx: PostContext<'_>,
    req: request::GetCharmFirstRewardRequest,
) -> PlayerResponse {
    ctx.player().execute(Act12SideCommand::FirstReward { activity_id: req.activity_id }).await
}

pub(crate) async fn activity_recycle_charms(
    ctx: PostContext<'_>,
    req: request::RecycleCharmsRequest,
) -> PlayerResponse {
    ctx.player().execute(Act12SideCommand::Recycle { activity_id: req.activity_id }).await
}

pub(crate) async fn charm_set_squad(
    ctx: PostContext<'_>,
    req: request::CharmSetSquadRequest,
) -> PlayerResponse {
    ctx.player().execute(Act12SideCommand::SetSquad { squad: req.squad }).await
}
