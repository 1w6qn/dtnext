use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::Act46SideCommand;

crate::bindings::player_commands! {
    start_game(req: request::MonopolyStartGameRequest) =>
        Act46SideCommand::StartGame { activity_id: req.activity_id, stage_id: req.stage_id };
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

crate::bindings::player_commands! {
    end_round(req: request::MonopolyEndRoundRequest) =>
        Act46SideCommand::EndRound { activity_id: req.activity_id };
    settle_game(req: request::MonopolySettleGameRequest) =>
        Act46SideCommand::SettleGame { activity_id: req.activity_id };
}
