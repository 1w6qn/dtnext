use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::Act46SideCommand;

crate::bindings::player_commands! {
    start_game(request::MonopolyStartGameRequest => Act46SideCommand::StartGame { activity_id, stage_id });
    move_to(req: request::MonopolyMoveRequest) prepare {
        let Ok(index) = i32::try_from(req.index) else {
            return bad_request();
        };
    } => Act46SideCommand::Move { activity_id: req.activity_id, index };
    mining(req: request::MonopolyMiningRequest) prepare {
        let Ok(index) = i32::try_from(req.index) else {
            return bad_request();
        };
    } => Act46SideCommand::Mining { activity_id: req.activity_id, index };
    end_round(request::MonopolyEndRoundRequest => Act46SideCommand::EndRound { activity_id });
    settle_game(request::MonopolySettleGameRequest => Act46SideCommand::SettleGame { activity_id });
}
