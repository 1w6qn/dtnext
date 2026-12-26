use super::battle_support::resolve_battle_assist;
use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_shard::player_ops;

pub(crate) async fn quest_battle_start(
    ctx: PostContext<'_>,
    req: request::DefaultStartBattleRequest,
) -> PlayerResponse {
    use dtnext_rules::battle::continuous::AutoDeploy;
    let read_times = |value: &serde_json::Value| {
        value.get("battleTimes").and_then(serde_json::Value::as_i64)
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
    let assist = match resolve_battle_assist(ctx.state, &ctx.uid, player.now, &req.assist_friend).await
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
    ctx.finish_battle(
        "quest",
        player_ops::battle::QuestBattleFinish {
            data: req.data,
            battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
            lone_trail_entry,
        },
    )
    .await
}

crate::bindings::forward_commands! {
    combat => [player_ops::battle] {
        quest_battle_continue(req) => player_ops::battle::QuestBattleContinue {
            data: req.data,
            battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
        };
        char_build_addon_battle_start(req) => player_ops::battle::CharBuildAddonBattleStart {
            char_id: req.char_id,
            stage_id: req.stage_id,
            squad: req.squad,
        };
        char_build_addon_battle_finish(req) =>
            player_ops::battle::CharBuildAddonBattleFinish { data: req.data };
        campaign_v2_battle_start(req, start_battle_with_assist(assist)) =>
            player_ops::campaign::CampaignV2BattleStart {
                start_ts: req.start_ts,
                stage_id: req.stage_id,
                use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
                squad: req.squad,
                assist_friend: assist.assist_friend,
                provider_uid: assist.provider_uid,
                provider_is_friend: assist.provider_is_friend,
                is_replay: req.is_replay.unwrap_or(false),
            };
        campaign_v2_battle_finish(req, finish_battle("campaign")) =>
            player_ops::campaign::CampaignV2BattleFinish { data: req.data };
        training_ground_battle_finish(req) prepare {
            // 新版结算在 battleData 中提供 isCheat。
            let is_cheat = req.is_cheat.or_else(|| {
                req.battle_data.get("isCheat").and_then(serde_json::Value::as_str).map(str::to_string)
            });
        } => player_ops::battle::TrainingGroundBattleFinish { data: req.data, is_cheat };
        battle_sweep(req) => player_ops::campaign::CampaignBattleSweep {
            stage_id: req.stage_id,
            item_id: req.item_id.unwrap_or_default(),
            inst_id: req.inst_id,
        };
    };
    manual { quest_battle_start, quest_battle_finish, act25side_battle_start, act25side_battle_finish, }
}
