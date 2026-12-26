use dtnext_shard::player_ops::football::{Football, FootballCommand};

use crate::bindings::PlayerResponse;
use crate::server::{bad_request, start_battle_assist, PostContext};

crate::bindings::forward_commands! {
    football {
        battle_start(req) prepare {
            let assist_friend = start_battle_assist(&req.assist_friend);
            if !req.assist_friend.is_null() && assist_friend.is_none() {
                return bad_request();
            }
        } => Football {
            activity_id: req.activity_id,
            command: FootballCommand::Start {
                stage_id: req.stage_id,
                squad: req.squad,
                assist_friend,
            },
        };
        battle_finish(req) => Football {
            activity_id: req.activity_id,
            command: FootballCommand::Finish { data: req.data, battle_data: req.battle_data },
        };
    };
}
