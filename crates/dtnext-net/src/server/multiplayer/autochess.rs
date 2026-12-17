use bytes::Bytes;
use dtnext_contract::request;
use dtnext_rules::autochess::chess_pool::system_assist_chess_id;
use dtnext_shard::player_ops::autochess::AutoChess;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use crate::server::{
    assist::select_strangers, bad_request, send_to_shard, service_unavailable, shard_reply,
};
use crate::state::ServerState;

pub(super) async fn invite(
    state: &ServerState,
    uid: &str,
    activity: &str,
    now: i64,
    action: &'static str,
    mut args: Value,
) -> Response<Full<Bytes>> {
    args["activityId"] = json!(activity);
    args["legacySeason"] = json!(dtnext_rules::autochess::data::is_legacy_activity(activity));
    let result = send_to_shard(state, uid, now, AutoChess {
        action,
        args,
    }).await;
    shard_reply(result, 200)
}

pub(crate) async fn sync_info(
    ctx: PostContext<'_>,
    request: request::ActAutoChessSyncInfoRequest,
) -> PlayerResponse {
    season_sync_info(ctx, request).await
}

pub(crate) async fn season_sync_info(
    ctx: PostContext<'_>,
    request: request::ActAutoChessSyncInfoRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args =
        json!({"actId": request.act_id, "serverAddress": ctx.state.autochess_address(ctx.host)});
    execute(&ctx, now, "syncInfo", args).await
}

pub(crate) async fn create_team(
    ctx: PostContext<'_>,
    request: request::AutoChessCreateTeamRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let Some(server_address) = ctx.state.autochess_address(ctx.host) else {
        return service_unavailable();
    };
    let args = json!({
        "activityId": request.activity_id,
        "modeId": request.mode_id,
        "matchOpt": request.match_opt,
        "matchFlag": request.match_flag,
        "serverAddress": server_address,
    });
    execute(&ctx, now, "createTeam", args).await
}

pub(crate) async fn join_team(
    ctx: PostContext<'_>,
    request: request::AutoChessJoinTeamRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    // 未能为加入者解析出连接地址时，不能占用席位并把房主的地址发给对方。
    let Some(address) = ctx.state.autochess_address(ctx.host) else {
        return service_unavailable();
    };
    let args = json!({
        "activityId":request.activity_id, "teamId":request.team_id,
        "serverAddress":address,
    });
    execute(&ctx, now, "joinTeam", args).await
}

pub(crate) async fn start_match(
    ctx: PostContext<'_>,
    request: request::AutoChessStartMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let Some(address) = ctx.state.autochess_address(ctx.host) else {
        return service_unavailable();
    };
    let args = json!({
        "activityId":request.activity_id, "option":request.option, "serverAddress":address,
    });
    execute(&ctx, now, "startMatch", args).await
}

pub(crate) async fn query_match(
    ctx: PostContext<'_>,
    request: request::AutoChessQueryMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId":request.activity_id, "needLeave":request.need_leave,
        "serverAddress":ctx.state.autochess_address(ctx.host)});
    execute(&ctx, now, "queryMatch", args).await
}

pub(crate) async fn get_scene_info(
    ctx: PostContext<'_>,
    request: request::ActAutoChessGetSceneInfoRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    // A persisted room address may belong to another instance after a restart.
    let Some(address) = ctx.state.autochess_address(ctx.host) else {
        return service_unavailable();
    };
    let args = json!({
        "actId": request.act_id,
        "gameId": request.game_id,
        "serverAddress": address,
    });
    execute(&ctx, now, "getSceneInfo", args).await
}

pub(crate) async fn quit_game(
    ctx: PostContext<'_>,
    request: request::AutoChessQuitGameRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id, "gameId": request.game_id});
    execute(&ctx, now, "quitGame", args).await
}

pub(crate) async fn quit_single_game(
    ctx: PostContext<'_>,
    request: request::AutoChessQuitSingleGameRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id, "sceneId": request.scene_id});
    execute(&ctx, now, "quitSingleGame", args).await
}

pub(crate) async fn set_chess_pool_deploy(
    ctx: PostContext<'_>,
    request: request::AutoChessSetChessPoolDeployRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"actId": request.act_id, "chessPool": request.chess_pool});
    execute(&ctx, now, "setChessPoolDeploy", args).await
}

pub(crate) async fn set_chess_pool_diy_char(
    ctx: PostContext<'_>,
    request: request::AutoChessSetChessPoolDiyCharRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"actId": request.act_id, "diyChessPool": request.diy_chess_pool});
    execute(&ctx, now, "setChessPoolDiyChar", args).await
}

pub(crate) async fn get_friend_char_assist_list(
    ctx: PostContext<'_>,
    request: request::AutoChessGetFriendAssistListRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    if request.char_id.is_empty() {
        return bad_request();
    }
    let lookup = json!({
        "actId": request.act_id,
        "charId": request.char_id,
        "legacySeason": ctx.endpoint.path.starts_with("/activity/autochessSeason/"),
    });
    let entries = match assist_list(ctx.state.as_ref(), ctx.uid.as_str(), now, &lookup).await {
        Ok(entries) => entries,
        Err(response) => return response,
    };
    let args = json!({"actId": request.act_id, "assistList": entries});
    execute(&ctx, now, "getFriendCharAssistList", args).await
}

pub(crate) async fn set_chess_pool_assist(
    ctx: PostContext<'_>,
    request: request::AutoChessSetFriendAssistRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let uid = ctx.uid.as_str();
    let state = ctx.state.as_ref();
    let lender = &request.assist_uid;
    let system_chess_id = system_assist_chess_id(lender);
    let system = system_chess_id.is_some();
    if lender == uid
        || system_chess_id.is_some_and(|id| id != request.assist_chess_id)
        || (!system && !state.autochess_uid_is_valid(lender))
        || request.assist_chess_id.is_empty()
    {
        return bad_request();
    }
    let alias = state.social().read(|social| {
        social
            .friends(uid)
            .into_iter()
            .find(|friend| friend.uid == *lender)
            .map_or_else(String::new, |friend| friend.alias)
    });
    let mut args = json!({
        "actId": request.act_id,
        "assistChessId": request.assist_chess_id,
        "assistUid": lender,
        "legacySeason": ctx.endpoint.path.starts_with("/activity/autochessSeason/"),
    });
    let lookup = if system {
        assist_candidate(state, uid, now, &args, true).await
    } else {
        assist_candidate(state, lender, now, &args, false).await
    };
    let mut candidate = match lookup {
        Ok(candidate) if candidate["slot"].is_object() => candidate,
        Ok(_) => return bad_request(),
        Err(response) => return response,
    };
    candidate["slot"]["assistInfo"]["alias"] = json!(alias);
    args["candidate"] = candidate;
    execute(&ctx, now, "setChessPoolAssist", args).await
}

pub(crate) async fn remove_chess_pool_char(
    ctx: PostContext<'_>,
    request: request::AutoChessRemoveChessPoolCharRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"actId": request.act_id, "chessId": request.chess_id});
    execute(&ctx, now, "removeChessPoolChar", args).await
}

pub(crate) async fn start_guide_battle(
    ctx: PostContext<'_>,
    request: request::AutoChessTrainingBattleStartRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id, "stageId": request.stage_id});
    execute(&ctx, now, "startGuideBattle", args).await
}

pub(crate) async fn finish_guide_battle(
    ctx: PostContext<'_>,
    request: request::AutoChessTrainingBattleFinishRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({
        "activityId": request.activity_id, "data": request.data, "battleData": request.battle_data,
    });
    execute(&ctx, now, "finishGuideBattle", args).await
}

pub(crate) async fn multi_battle_start(
    ctx: PostContext<'_>,
    request: request::AutoChessMultiBattleStartRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id, "sceneId": request.scene_id});
    execute(&ctx, now, "multiBattleStart", args).await
}

pub(crate) async fn multi_battle_finish(
    ctx: PostContext<'_>,
    request: request::AutoChessMultiBattleFinishRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({
        "activityId": request.activity_id,
        "sceneId": request.scene_id,
        "data": request.data,
        "battleData": request.battle_data,
    });
    execute(&ctx, now, "multiBattleFinish", args).await
}

pub(crate) async fn settle_game(
    ctx: PostContext<'_>,
    request: request::AutoChessSettleGameRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id, "quitBattle": request.quit_battle});
    execute(&ctx, now, "settleGame", args).await
}

pub(crate) async fn settle_like(
    ctx: PostContext<'_>,
    request: request::AutoChessSettleLikeRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id, "uid":request.uid});
    execute(&ctx, now, "settleLike", args).await
}

pub(crate) async fn season_report(
    ctx: PostContext<'_>,
    request: request::ActivityReportPlayerRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({
        "activityId": request.activity_id, "uid": request.uid, "reasons": request.reasons,
    });
    execute(&ctx, now, "report", args).await
}

pub(crate) async fn get_good_list(
    ctx: PostContext<'_>,
    request: request::TemplateGetGoodListRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"shopId": request.shop_id});
    execute(&ctx, now, "getGoodList", args).await
}

pub(crate) async fn buy_good(
    ctx: PostContext<'_>,
    request: request::TemplateBuyGoodRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args =
        json!({"shopId": request.shop_id, "goodId": request.good_id, "count": request.count});
    execute(&ctx, now, "buyGood", args).await
}

pub(crate) async fn recv_accumulative_prize(
    ctx: PostContext<'_>,
    request: request::TemplateRecvAccumulativePrizeRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"shopId": request.shop_id});
    execute(&ctx, now, "recvAccumulativePrize", args).await
}

pub(crate) async fn choose_skin(
    ctx: PostContext<'_>,
    request: request::AutoChessChooseSkinRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"skinId": request.skin_id});
    execute(&ctx, now, "chooseSkin", args).await
}

pub(crate) async fn choose_skin_voice(
    ctx: PostContext<'_>,
    request: request::AutoChessChooseSkinVoiceRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"skinId": request.skin_id, "voiceLan": request.voice_lan});
    execute(&ctx, now, "chooseSkinVoice", args).await
}

async fn execute(
    ctx: &PostContext<'_>,
    now: i64,
    action: &'static str,
    mut args: Value,
) -> PlayerResponse {
    if ctx.endpoint.path.starts_with("/activity/autochessSeason/") {
        args["legacySeason"] = json!(true);
    }
    if matches!(action, "createTeam" | "joinTeam" | "startMatch") {
        args["releaseHint"] = json!(ctx.state.observed_build(&ctx.uid));
    }
    args["phaseNow"] = json!(ctx.clock.for_realtime_phases().server_time_seconds());
    let out = send_to_shard(&ctx.state, &ctx.uid, now, AutoChess { action, args }).await;
    shard_reply(out, 200)
}

async fn assist_candidate(
    state: &ServerState,
    uid: &str,
    now: i64,
    args: &Value,
    system: bool,
) -> Result<Value, Response<Full<Bytes>>> {
    let result = send_to_shard(state, uid, now, AutoChess {
        action: if system { "systemAssistCandidate" } else { "assistCandidate" },
        args: args.clone(),
    })
    .await;
    super::decode_reply(result, None)
}

async fn assist_list(
    state: &ServerState,
    uid: &str,
    now: i64,
    query: &Value,
) -> Result<Vec<Value>, Response<Full<Bytes>>> {
    let mut friends = state.social().read(|social| social.friends(uid));
    friends.retain(|friend| friend.uid != uid);
    let registered = state.registered_social_ids().ok_or_else(service_unavailable)?;
    let excluded = friends.iter().map(|friend| friend.uid.as_str()).chain(std::iter::once(uid));
    let public: Vec<_> = select_strangers(&registered, excluded, 0, 20).cloned().collect();
    let candidates = friends
        .into_iter()
        .map(|friend| (friend.uid, true, friend.alias, friend.star))
        .chain(
            public
                .into_iter()
                .map(|uid| (uid, false, String::new(), false)),
        );
    let mut entries = Vec::new();
    for (lender, friend, alias, star) in candidates {
        let candidate = assist_candidate(state, &lender, now, query, false).await?;
        if let Some(mut entry) = candidate.get("entry").cloned() {
            entry["aliasName"] = json!(alias);
            entry["isFriend"] = json!(friend);
            entry["canRequestFriend"] = json!(!friend);
            entry["isStarFriend"] = json!(star);
            entries.push(entry);
        }
    }
    if entries.is_empty() {
        let candidate = assist_candidate(state, uid, now, query, true).await?;
        if let Some(entry) = candidate.get("entry") {
            entries.push(entry.clone());
        }
    }
    Ok(entries)
}
