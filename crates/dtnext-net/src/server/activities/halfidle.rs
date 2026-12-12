use crate::bindings::PlayerResponse;
use crate::server::{bad_request, resolve_assist_snapshot, PostContext};
use dtnext_contract::request;
use dtnext_rules::halfidle::{Action, Upgrade};
use dtnext_shard::player_ops::halfidle::Halfidle;
use serde_json::json;

crate::bindings::player_commands! {
    battle_start(r: request::Act1VHalfIdleBattleStartRequest) => Halfidle {
        activity_id: r.activity_id,
        command: Action::Start { stage: r.stage_id, slots: r.slots, traps: r.traps },
    };
    battle_finish(r: request::Act1VHalfIdleBattleFinishRequest) => Halfidle {
        activity_id: r.activity_id,
        command: Action::Finish { data: r.data, stats: r.battle_data, settlement: r.halfidle_data },
    };
    refresh_product(r: request::Act1VHalfIdleRefreshRequest) =>
        Halfidle { activity_id: r.activity_id, command: Action::RefreshProduct };
    harvest(r: request::Act1VHalfIdleHarvestRequest) =>
        Halfidle { activity_id: r.activity_id, command: Action::Harvest };
    unlock_tech(r: request::Act1VHalfIdleUnlockTechRequest) =>
        Halfidle { activity_id: r.activity_id, command: Action::UnlockTech(r.tech_id) };
    recruit_normal(r: request::Act1VHalfIdleRecruitNormalRequest) => Halfidle {
        activity_id: r.activity_id,
        command: Action::RecruitNormal { pool: r.pool_id, count: r.count },
    };
    recruit_direct(r: request::Act1VHalfIdleRecruitDirectRequest) => Halfidle {
        activity_id: r.activity_id,
        command: Action::RecruitDirect { pool: r.pool_id, character: r.char_id },
    };
    upgrade_char(r: request::Act1VHalfIdleCharUpgradeLevelRequest) => Halfidle {
        activity_id: r.activity_id,
        command: Action::Upgrade { character: r.char_id, target: r.dest_lvl, kind: Upgrade::Level },
    };
    upgrade_skill(r: request::Act1VHalfIdleCharUpgradeSkillRequest) => Halfidle {
        activity_id: r.activity_id,
        command: Action::Upgrade { character: r.char_id, target: r.dest_lvl, kind: Upgrade::Skill },
    };
    evolve_char(r: request::Act1VHalfIdleCharUpgradeEliteRequest) => Halfidle {
        activity_id: r.activity_id,
        command: Action::Upgrade {
            character: r.char_id,
            target: r.dest_evolve_phase,
            kind: Upgrade::Evolve,
        },
    };
}

pub(crate) async fn replace_rate(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleReplaceIncomeRequest,
) -> PlayerResponse {
    if !matches!(r.replace, 0 | 1) {
        return bad_request();
    }
    ctx.player()
        .execute(Halfidle {
            activity_id: r.activity_id,
            command: Action::ReplaceRate { stage: r.stage_id, replace: r.replace == 1 },
        })
        .await
}

pub(crate) async fn set_assist_char(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleSetAssistRequest,
) -> PlayerResponse {
    let snapshot = match resolve_assist_snapshot(
        &ctx.state,
        &ctx.uid,
        ctx.clock.server_time_seconds(),
        &r.assist_friend,
    )
    .await
    {
        Ok(snapshot) => snapshot,
        Err(response) => return response,
    };
    let friend = if snapshot.is_null() { snapshot } else { json!({"assistChar": snapshot}) };
    ctx.player()
        .execute(Halfidle {
            activity_id: r.activity_id,
            command: Action::SetAssist { index: r.index, friend },
        })
        .await
}
