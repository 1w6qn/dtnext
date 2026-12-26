use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_rules::halfidle::{Action, Upgrade};
use dtnext_shard::player_ops::halfidle::Halfidle;
use serde_json::json;

crate::bindings::scoped_commands! {
    contract halfidle => Halfidle(r) { activity_id: r.activity_id, command } {
        battle_start =>
            Action::Start { stage: r.stage_id, slots: r.slots, traps: r.traps };
        battle_finish =>
            Action::Finish { data: r.data, stats: r.battle_data, settlement: r.halfidle_data };
        refresh_product => Action::RefreshProduct;
        harvest => Action::Harvest;
        unlock_tech => Action::UnlockTech(r.tech_id);
        recruit_normal =>
            Action::RecruitNormal { pool: r.pool_id, count: r.count };
        recruit_direct =>
            Action::RecruitDirect { pool: r.pool_id, character: r.char_id };
        upgrade_char =>
            Action::Upgrade { character: r.char_id, target: r.dest_lvl, kind: Upgrade::Level };
        upgrade_skill =>
            Action::Upgrade { character: r.char_id, target: r.dest_lvl, kind: Upgrade::Skill };
        evolve_char =>
            Action::Upgrade { character: r.char_id, target: r.dest_evolve_phase, kind: Upgrade::Evolve };
    }
}

crate::bindings::forward_commands! {
    halfidle {
        replace_rate(r) prepare {
            if !matches!(r.replace, 0 | 1) {
                return bad_request();
            }
        } => Halfidle {
            activity_id: r.activity_id,
            command: Action::ReplaceRate { stage: r.stage_id, replace: r.replace == 1 },
        };
        set_assist_char(r, execute_with_assist(snapshot)) => {
            let friend = if snapshot.is_null() { snapshot } else { json!({"assistChar": snapshot}) };
            Halfidle {
                activity_id: r.activity_id,
                command: Action::SetAssist { index: r.index, friend },
            }
        };
    };
}
