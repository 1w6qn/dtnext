use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_shard::player_ops::{
    activity::{Act42D0, Act42D0Command, ActDpCommand},
    side_story::{Act24Side, Act24SideCommand},
};

crate::server::bindings::forward_commands! {
    activity_battle;
    [ActDpCommand] {
        act_dp_battle_start as Start via execute_with_assist(assist_friend),
        act_dp_battle_finish as Finish,
    }
    [Act24Side { activity_id, command: Act24SideCommand }] {
        act24side_battle_start as BattleStart via start_battle_with_assist(),
        act24side_battle_finish as BattleFinish via finish_battle("act24side"),
    }
    [Act42D0 { activity_id, command: Act42D0Command, challenge = false }] {
        act42d0_battle_start as Start via execute_with_assist(assist_friend),
        act42d0_battle_finish as Finish,
    }
    [Act42D0 { activity_id, command: Act42D0Command, challenge = true, buffs = Vec::new() }] {
        act42d0_challenge_start as Start via execute_with_assist(assist_friend),
    }
    [Act42D0 { activity_id, command: Act42D0Command, challenge = true }] {
        act42d0_challenge_finish as Finish,
    }
}
