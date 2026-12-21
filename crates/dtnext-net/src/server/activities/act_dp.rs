use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::ActDpCommand;

crate::bindings::player_commands! {
    battle_start(req: request::ActVasebreakerBattleStartRequest, execute_with_assist(assist_friend)) =>
        ActDpCommand::Start {
            stage_id: req.stage_id,
            squad: req.squad,
            assist_friend,
        };
    battle_finish(req: request::ActVasebreakerBattleFinishRequest) prepare {
        if !req.battle_data.is_object()
            || !(req.one_click_activation.is_null() || req.one_click_activation.is_object())
            || !(req.trap_status.is_null() || req.trap_status.is_array())
        {
            return bad_request();
        }
    } => ActDpCommand::Finish {
        data: req.data,
        battle_data: req.battle_data,
        one_click_activation: req.one_click_activation,
        trap_status: req.trap_status,
    };
}
