use dtnext_contract::request;
use dtnext_shard::player_ops::football::{Football, FootballCommand};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, start_battle_assist};

crate::bindings::player_commands! {
    battle_start(req: request::FootballBattleStartRequest) prepare {
        let assist_friend = start_battle_assist(&req.assist_friend);
        if !req.assist_friend.is_null() && assist_friend.is_none() {
            return bad_request();
        }
        let command = FootballCommand::Start {
            stage_id: req.stage_id,
            squad: req.squad,
            assist_friend,
        };
    } => Football {
        activity_id: req.activity_id,
        command,
    };
    battle_finish(req: request::FootballBattleFinishRequest) prepare {
        let command = FootballCommand::Finish {
            data: req.data,
            battle_data: req.battle_data,
        };
    } => Football {
        activity_id: req.activity_id,
        command,
    };
}
