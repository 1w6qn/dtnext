use crate::bindings::PlayerResponse;
use crate::server::{bad_request, resolve_assist_snapshot, PostContext};
use dtnext_contract::request;
use dtnext_rules::halfidle::{Action, Upgrade};
use dtnext_shard::player_ops::halfidle::Halfidle;
use serde_json::json;

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleBattleStartRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Halfidle {
            activity_id: r.activity_id,
            command: Action::Start { stage: r.stage_id, slots: r.slots, traps: r.traps },
        })
        .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleBattleFinishRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Halfidle {
            activity_id: r.activity_id,
            command: Action::Finish { data: r.data, stats: r.battle_data, settlement: r.halfidle_data },
        })
        .await
}

pub(crate) async fn refresh_product(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleRefreshRequest,
) -> PlayerResponse {
    ctx.player().execute(Halfidle { activity_id: r.activity_id, command: Action::RefreshProduct }).await
}

pub(crate) async fn harvest(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleHarvestRequest,
) -> PlayerResponse {
    ctx.player().execute(Halfidle { activity_id: r.activity_id, command: Action::Harvest }).await
}

pub(crate) async fn unlock_tech(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleUnlockTechRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Halfidle { activity_id: r.activity_id, command: Action::UnlockTech(r.tech_id) })
        .await
}

pub(crate) async fn recruit_normal(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleRecruitNormalRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Halfidle {
            activity_id: r.activity_id,
            command: Action::RecruitNormal { pool: r.pool_id, count: r.count },
        })
        .await
}

pub(crate) async fn recruit_direct(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleRecruitDirectRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Halfidle {
            activity_id: r.activity_id,
            command: Action::RecruitDirect { pool: r.pool_id, character: r.char_id },
        })
        .await
}

pub(crate) async fn upgrade_char(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleCharUpgradeLevelRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Halfidle {
            activity_id: r.activity_id,
            command: Action::Upgrade { character: r.char_id, target: r.dest_lvl, kind: Upgrade::Level },
        })
        .await
}

pub(crate) async fn upgrade_skill(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleCharUpgradeSkillRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Halfidle {
            activity_id: r.activity_id,
            command: Action::Upgrade { character: r.char_id, target: r.dest_lvl, kind: Upgrade::Skill },
        })
        .await
}

pub(crate) async fn evolve_char(
    ctx: PostContext<'_>,
    r: request::Act1VHalfIdleCharUpgradeEliteRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Halfidle {
            activity_id: r.activity_id,
            command: Action::Upgrade {
                character: r.char_id,
                target: r.dest_evolve_phase,
                kind: Upgrade::Evolve,
            },
        })
        .await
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
