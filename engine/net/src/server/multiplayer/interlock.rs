use dtnext_shard::player_ops::interlock::{Interlock, InterlockCommand};

use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;

crate::server::bindings::forward_commands! {
    interlock;
    [Interlock { activity_id, command: InterlockCommand }] {
        milestone as Claim, refresh_squad, set_squad, set_defend,
    }
    [Interlock { activity_id, command: InterlockCommand, milestone_id = None }] {
        milestone_batch as Claim,
    }
    [Interlock { activity_id, command: InterlockCommand, practice = false, replay = false, final_trial = false }] {
        battle_start as Start,
    }
    [Interlock { activity_id, command: InterlockCommand, final_trial = true }] {
        final_battle_start as Start, final_battle_finish as Finish,
    }
    [Interlock { activity_id, command: InterlockCommand, final_trial = false }] {
        battle_finish as Finish,
    }
}
