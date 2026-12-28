use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_shard::player_ops::side_story::{Act24Side, Act24SideCommand};

crate::bindings::forward_commands! {
    act24side {
        battle_start(req, start_battle_with_assist(assist)) => Act24Side {
            activity_id: req.activity_id,
            command: Act24SideCommand::BattleStart {
                stage_id: req.stage_id,
                use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
                squad: req.squad,
                assist_friend: assist.assist_friend,
                provider_uid: assist.provider_uid,
                provider_is_friend: assist.provider_is_friend,
                is_replay: req.is_replay.unwrap_or(false),
            },
        };
        battle_finish(req, finish_battle("act24side")) => Act24Side {
            activity_id: req.activity_id,
            command: Act24SideCommand::BattleFinish {
                data: req.data,
                battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
            },
        };
    };
}
