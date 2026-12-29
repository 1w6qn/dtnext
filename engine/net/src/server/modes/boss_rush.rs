use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_shard::player_ops::boss_rush::{BossRush, BossRushCommand};

crate::server::bindings::forward_commands! {
    boss_rush;
    [BossRush { activity_id, command: BossRushCommand }] {
        battle_start as Start via execute_with_assist(assist_friend),
        battle_finish as Finish,
        relic_select as SelectRelic, relic_upgrade as UpgradeRelic,
    }
}
