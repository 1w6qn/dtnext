use crate::bindings::PlayerResponse;
use crate::server::{bad_request, resolve_assist_snapshot, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::ActDpCommand;

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    req: request::ActVasebreakerBattleStartRequest,
) -> PlayerResponse {
    if !req.squad.is_null() && !req.squad.is_object() {
        return bad_request();
    }
    let assist_friend = match resolve_assist_snapshot(
        &ctx.state,
        &ctx.uid,
        ctx.clock.server_time_seconds(),
        &req.assist_friend,
    )
    .await
    {
        Ok(assist_friend) => assist_friend,
        Err(response) => return response,
    };
    ctx.player()
        .execute(ActDpCommand::Start { stage_id: req.stage_id, squad: req.squad, assist_friend })
        .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    req: request::ActVasebreakerBattleFinishRequest,
) -> PlayerResponse {
    if !req.battle_data.is_object()
        || !(req.one_click_activation.is_null() || req.one_click_activation.is_object())
        || !(req.trap_status.is_null() || req.trap_status.is_array())
    {
        return bad_request();
    }
    ctx.player()
        .execute(ActDpCommand::Finish {
            data: req.data,
            battle_data: req.battle_data,
            one_click_activation: req.one_click_activation,
            trap_status: req.trap_status,
        })
        .await
}
