use dtnext_shard::player_ops::football::{Football, FootballCommand};

use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;

crate::server::bindings::forward_commands! {
    football;
    [Football { activity_id, command: FootballCommand }] {
        battle_start as Start via execute_with_assist_id(assist_friend),
        battle_finish as Finish,
    }
}
