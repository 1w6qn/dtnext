use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_rules::halfidle::{Action, Upgrade};
use dtnext_shard::player_ops::halfidle::Halfidle;
use serde_json::json;

crate::bindings::scoped_commands! {
    Halfidle(r) { activity_id: r.activity_id, command } {
        battle_start: Act1VHalfIdleBattleStartRequest =>
            Action::Start { stage: r.stage_id, slots: r.slots, traps: r.traps };
        battle_finish: Act1VHalfIdleBattleFinishRequest =>
            Action::Finish { data: r.data, stats: r.battle_data, settlement: r.halfidle_data };
        refresh_product: Act1VHalfIdleRefreshRequest => Action::RefreshProduct;
        harvest: Act1VHalfIdleHarvestRequest => Action::Harvest;
        unlock_tech: Act1VHalfIdleUnlockTechRequest => Action::UnlockTech(r.tech_id);
        recruit_normal: Act1VHalfIdleRecruitNormalRequest =>
            Action::RecruitNormal { pool: r.pool_id, count: r.count };
        recruit_direct: Act1VHalfIdleRecruitDirectRequest =>
            Action::RecruitDirect { pool: r.pool_id, character: r.char_id };
        upgrade_char: Act1VHalfIdleCharUpgradeLevelRequest =>
            Action::Upgrade { character: r.char_id, target: r.dest_lvl, kind: Upgrade::Level };
        upgrade_skill: Act1VHalfIdleCharUpgradeSkillRequest =>
            Action::Upgrade { character: r.char_id, target: r.dest_lvl, kind: Upgrade::Skill };
        evolve_char: Act1VHalfIdleCharUpgradeEliteRequest =>
            Action::Upgrade { character: r.char_id, target: r.dest_evolve_phase, kind: Upgrade::Evolve };
    }
}

crate::bindings::player_commands! {
    replace_rate(r: request::Act1VHalfIdleReplaceIncomeRequest) prepare {
        if !matches!(r.replace, 0 | 1) {
            return bad_request();
        }
    } => Halfidle {
        activity_id: r.activity_id,
        command: Action::ReplaceRate { stage: r.stage_id, replace: r.replace == 1 },
    };
    set_assist_char(r: request::Act1VHalfIdleSetAssistRequest, execute_with_assist(snapshot)) => {
        let friend = if snapshot.is_null() { snapshot } else { json!({"assistChar": snapshot}) };
        Halfidle {
            activity_id: r.activity_id,
            command: Action::SetAssist { index: r.index, friend },
        }
    };
}
