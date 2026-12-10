use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::Act46SideCommand;

pub(crate) async fn start_game(
    ctx: PostContext<'_>,
    req: request::MonopolyStartGameRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act46SideCommand::StartGame { activity_id: req.activity_id, stage_id: req.stage_id })
        .await
}

pub(crate) async fn move_to(ctx: PostContext<'_>, req: request::MonopolyMoveRequest) -> PlayerResponse {
    let Ok(index) = i32::try_from(req.index) else {
        return bad_request();
    };
    ctx.player().execute(Act46SideCommand::Move { activity_id: req.activity_id, index }).await
}

pub(crate) async fn mining(ctx: PostContext<'_>, req: request::MonopolyMiningRequest) -> PlayerResponse {
    let Ok(index) = i32::try_from(req.index) else {
        return bad_request();
    };
    ctx.player().execute(Act46SideCommand::Mining { activity_id: req.activity_id, index }).await
}

pub(crate) async fn end_round(
    ctx: PostContext<'_>,
    req: request::MonopolyEndRoundRequest,
) -> PlayerResponse {
    ctx.player().execute(Act46SideCommand::EndRound { activity_id: req.activity_id }).await
}

pub(crate) async fn settle_game(
    ctx: PostContext<'_>,
    req: request::MonopolySettleGameRequest,
) -> PlayerResponse {
    ctx.player().execute(Act46SideCommand::SettleGame { activity_id: req.activity_id }).await
}
