use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_rules::halfidle::{Action, Upgrade};
use dtnext_shard::player_ops::halfidle::Halfidle;
use serde_json::json;

crate::server::bindings::forward_commands! {
    halfidle {
        unlock_tech(r) => Halfidle {
            activity_id: r.activity_id,
            command: Action::UnlockTech(r.tech_id),
        };
        set_assist_char(r, execute_with_assist(snapshot)) => {
            let friend = if snapshot.is_null() { snapshot } else { json!({"assistChar": snapshot}) };
            Halfidle {
                activity_id: r.activity_id,
                command: Action::SetAssist { index: r.index, friend },
            }
        };
    };
    [Halfidle { activity_id, command: Action }] {
        battle_start as Start, battle_finish as Finish, refresh_product, harvest,
        recruit_normal, recruit_direct, replace_rate,
    }
    [Halfidle { activity_id, command: Action, kind = Upgrade::Level }] { upgrade_char as Upgrade, }
    [Halfidle { activity_id, command: Action, kind = Upgrade::Skill }] { upgrade_skill as Upgrade, }
    [Halfidle { activity_id, command: Action, kind = Upgrade::Evolve }] { evolve_char as Upgrade, }
}
