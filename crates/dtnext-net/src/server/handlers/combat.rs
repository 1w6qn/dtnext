use super::battle_support::{finish_battle_reply, resolve_battle_assist, resolve_legacy_battle_assist};
use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_shard::player_ops;

pub(crate) async fn quest_battle_start(
    ctx: PostContext<'_>,
    req: request::DefaultStartBattleRequest,
) -> PlayerResponse {
    use dtnext_rules::battle::continuous::{AutoDeploy, MAX_ROUNDS};
    let read_times = |value: &serde_json::Value| {
        value
            .get("battleTimes")
            .and_then(serde_json::Value::as_i64)
            .filter(|times| (2..=MAX_ROUNDS).contains(times))
    };
    let auto_deploy = match (req.battle_type.unwrap_or(0), &req.continuous, &req.multiple) {
        (0, serde_json::Value::Null, serde_json::Value::Null) => None,
        (1, value, serde_json::Value::Null) | (1, serde_json::Value::Null, value) => {
            let Some(times) = read_times(value) else {
                return bad_request();
            };
            Some(AutoDeploy::Continuous(times))
        }
        (2, serde_json::Value::Null, value) => {
            let Some(times) = read_times(value) else {
                return bad_request();
            };
            Some(AutoDeploy::Multiple(times))
        }
        _ => return bad_request(),
    };
    let player = ctx.player();
    let assist = match resolve_battle_assist(&ctx.state, &ctx.uid, player.now, &req.assist_friend).await
    {
        Ok(assist) => assist,
        Err(response) => return response,
    };
    let is_replay = req.is_replay.unwrap_or(false);
    let six_star_tags = req
        .extra
        .get("sixStar")
        .and_then(|value| value.get("tags"))
        .and_then(serde_json::Value::as_array)
        .map(|tags| {
            tags.iter().filter_map(serde_json::Value::as_str).map(str::to_string).collect::<Vec<_>>()
        });
    player
        .execute(player_ops::battle::QuestBattleStart {
            stage_id: req.stage_id,
            start_ts: req.start_ts,
            use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
            squad: req.squad,
            assist_friend: assist.assist_friend,
            provider_uid: assist.provider_uid,
            provider_is_friend: assist.provider_is_friend,
            native_assist: assist.native_assist,
            is_replay,
            is_retro: req.is_retro.unwrap_or(false),
            six_star_tags,
            auto_deploy,
        })
        .await
}

pub(crate) async fn act25side_battle_start(
    ctx: PostContext<'_>,
    req: request::DefaultStartBattleRequest,
) -> PlayerResponse {
    if !req.stage_id.as_deref().is_some_and(|stage| stage.starts_with("act25side_")) {
        return bad_request();
    }
    quest_battle_start(ctx, req).await
}

pub(crate) async fn quest_battle_continue(
    ctx: PostContext<'_>,
    req: request::QuestBattleContinueRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::battle::QuestBattleContinue {
            data: req.data,
            battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
        })
        .await
}

pub(crate) async fn quest_battle_finish(
    ctx: PostContext<'_>,
    req: request::DefaultFinishBattleRequest,
) -> PlayerResponse {
    finish_quest(ctx, req, false).await
}

pub(crate) async fn act25side_battle_finish(
    ctx: PostContext<'_>,
    req: request::DefaultFinishBattleRequest,
) -> PlayerResponse {
    finish_quest(ctx, req, true).await
}

async fn finish_quest(
    ctx: PostContext<'_>,
    req: request::DefaultFinishBattleRequest,
    lone_trail_entry: bool,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let out = send_to_shard(
        &ctx.state,
        &ctx.uid,
        now,
        player_ops::battle::QuestBattleFinish {
            data: req.data,
            battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
            lone_trail_entry,
        },
    )
    .await;
    finish_battle_reply(&ctx.state, &ctx.uid, now, out, ctx.endpoint.status, "quest").await
}

pub(crate) async fn char_build_addon_battle_start(
    ctx: PostContext<'_>,
    req: request::AddonStageBattleStartRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::battle::CharBuildAddonBattleStart {
            char_id: req.char_id,
            stage_id: Some(req.stage_id),
            squad: req.squad,
        })
        .await
}

pub(crate) async fn char_build_addon_battle_finish(
    ctx: PostContext<'_>,
    req: request::AddonStageBattleFinishRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::battle::CharBuildAddonBattleFinish { data: req.data }).await
}

pub(crate) async fn quest_get_battle_replay(
    ctx: PostContext<'_>,
    req: request::LoadBattleReplayRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::battle::QuestGetBattleReplay { stage_id: req.stage_id }).await
}

pub(crate) async fn quest_save_battle_replay(
    ctx: PostContext<'_>,
    req: request::SaveBattleReplayRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::battle::QuestSaveBattleReplay {
            battle_id: req.battle_id,
            battle_replay: req.battle_replay,
        })
        .await
}

pub(crate) async fn campaign_v2_battle_start(
    ctx: PostContext<'_>,
    req: request::CampaignStartBattleRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let assist =
        match resolve_legacy_battle_assist(&ctx.state, &ctx.uid, player.now, &req.assist_friend).await {
            Ok(assist) => assist,
            Err(response) => return response,
        };
    let is_replay = req.is_replay.unwrap_or(false);
    player
        .execute(player_ops::campaign::CampaignV2BattleStart {
            stage_id: req.stage_id,
            use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
            squad: req.squad,
            assist_friend: assist.assist_friend,
            provider_uid: assist.provider_uid,
            provider_is_friend: assist.provider_is_friend,
            is_replay,
        })
        .await
}

pub(crate) async fn campaign_v2_battle_finish(
    ctx: PostContext<'_>,
    req: request::CampaignFinishBattleRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let out = send_to_shard(
        &ctx.state,
        &ctx.uid,
        now,
        player_ops::campaign::CampaignV2BattleFinish { data: req.data },
    )
    .await;
    finish_battle_reply(&ctx.state, &ctx.uid, now, out, ctx.endpoint.status, "campaign").await
}

pub(crate) async fn training_ground_battle_start(
    ctx: PostContext<'_>,
    req: request::TrainingCampStartBattleRequest,
) -> PlayerResponse {
    ctx.player().execute(player_ops::battle::TrainingGroundBattleStart { stage_id: req.stage_id }).await
}

pub(crate) async fn training_ground_battle_finish(
    ctx: PostContext<'_>,
    req: request::TrainingCampBattleFinishRequest,
) -> PlayerResponse {
    // 结算上下文兼容两种形状：新版 battleData.isCheat、旧版扁平 isCheat。
    let is_cheat = req.is_cheat.or_else(|| {
        req.battle_data.get("isCheat").and_then(serde_json::Value::as_str).map(str::to_string)
    });
    ctx.player()
        .execute(player_ops::battle::TrainingGroundBattleFinish { data: req.data, is_cheat })
        .await
}

pub(crate) async fn battle_sweep(
    ctx: PostContext<'_>,
    req: request::CampaignSweepRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::campaign::CampaignBattleSweep {
            stage_id: req.stage_id,
            item_id: req.item_id.unwrap_or_default(),
            inst_id: req.inst_id,
        })
        .await
}
