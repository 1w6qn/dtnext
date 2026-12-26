use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_shard::player_ops::boss_rush::{BossRush, BossRushCommand};

crate::bindings::forward_commands! {
    boss_rush {
        battle_start(req, execute_with_assist(assist_friend)) => BossRush {
            activity_id: req.activity_id,
            command: BossRushCommand::Start {
                stage_id: req.stage_id,
                team_id: req.team_id.unwrap_or_default(),
                own_slots: req.own_slots,
                assist_friend,
            },
        };
        battle_finish(req) prepare {
            if !req.battle_data.is_object() {
                return bad_request();
            }
        } => BossRush {
            activity_id: req.activity_id,
            command: BossRushCommand::Finish { data: req.data, battle_data: req.battle_data },
        };
    };
}

crate::bindings::scoped_commands! {
    contract boss_rush => BossRush(req) { activity_id: req.activity_id, command } {
        relic_select => BossRushCommand::SelectRelic { relic_id: req.relic_id };
        relic_upgrade => BossRushCommand::UpgradeRelic { relic_id: req.relic_id };
    }
}
