use dtnext_contract::request;
use dtnext_rules::autochess::chess_pool::system_assist_chess_id;
use dtnext_shard::player_ops::autochess::AutoChess;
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
) -> PlayerResponse {
    args["activityId"] = json!(activity);
    args["legacySeason"] = json!(dtnext_rules::autochess::data::is_legacy_activity(activity));
    let result = send_to_shard(state, uid, now, AutoChess {
        action,
        args,
    }).await;
    shard_reply(result, 200)
}

pub(crate) use season_sync_info as sync_info;

crate::bindings::json_commands! {
    call execute;
    season_sync_info(ActAutoChessSyncInfoRequest) => "syncInfo", { "actId": act_id };
    create_team(AutoChessCreateTeamRequest) => "createTeam", {
        "activityId": activity_id,
        "modeId": mode_id,
        "matchOpt": match_opt,
        "matchFlag": match_flag,
    };
    join_team(AutoChessJoinTeamRequest) => "joinTeam", { "activityId": activity_id, "teamId": team_id };
    start_match(AutoChessStartMatchRequest) => "startMatch",
        { "activityId": activity_id, "option": option };
    query_match(AutoChessQueryMatchRequest) => "queryMatch",
        { "activityId": activity_id, "needLeave": need_leave };
    get_scene_info(ActAutoChessGetSceneInfoRequest) => "getSceneInfo",
        { "actId": act_id, "gameId": game_id };
    quit_game(AutoChessQuitGameRequest) => "quitGame", { "activityId": activity_id, "gameId": game_id };
    quit_single_game(AutoChessQuitSingleGameRequest) => "quitSingleGame",
        { "activityId": activity_id, "sceneId": scene_id };
    set_chess_pool_deploy(AutoChessSetChessPoolDeployRequest) => "setChessPoolDeploy",
        { "actId": act_id, "chessPool": chess_pool };
    set_chess_pool_diy_char(AutoChessSetChessPoolDiyCharRequest) => "setChessPoolDiyChar",
        { "actId": act_id, "diyChessPool": diy_chess_pool };
    remove_chess_pool_char(AutoChessRemoveChessPoolCharRequest) => "removeChessPoolChar",
        { "actId": act_id, "chessId": chess_id };
    start_guide_battle(AutoChessTrainingBattleStartRequest) => "startGuideBattle",
        { "activityId": activity_id, "stageId": stage_id };
    finish_guide_battle(AutoChessTrainingBattleFinishRequest) => "finishGuideBattle",
        { "activityId": activity_id, "data": data, "battleData": battle_data };
    multi_battle_start(AutoChessMultiBattleStartRequest) => "multiBattleStart",
        { "activityId": activity_id, "sceneId": scene_id };
    multi_battle_finish(AutoChessMultiBattleFinishRequest) => "multiBattleFinish",
        { "activityId": activity_id, "sceneId": scene_id, "data": data, "battleData": battle_data };
    settle_game(AutoChessSettleGameRequest) => "settleGame",
        { "activityId": activity_id, "quitBattle": quit_battle };
    settle_like(AutoChessSettleLikeRequest) => "settleLike", { "activityId": activity_id, "uid": uid };
    season_report(ActivityReportPlayerRequest) => "report",
        { "activityId": activity_id, "uid": uid, "reasons": reasons };
    get_good_list(TemplateGetGoodListRequest) => "getGoodList", { "shopId": shop_id };
    buy_good(TemplateBuyGoodRequest) => "buyGood",
        { "shopId": shop_id, "goodId": good_id, "count": count };
    recv_accumulative_prize(TemplateRecvAccumulativePrizeRequest) => "recvAccumulativePrize",
        { "shopId": shop_id };
    choose_skin(AutoChessChooseSkinRequest) => "chooseSkin", { "skinId": skin_id };
    choose_skin_voice(AutoChessChooseSkinVoiceRequest) => "chooseSkinVoice",
        { "skinId": skin_id, "voiceLan": voice_lan };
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
    let mut args = json!({"actId": request.act_id});
    args["assistList"] = Value::Array(entries);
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
    let alias = state.social.read(|social| {
        social
            .friends(uid)
            .iter()
            .find(|friend| friend.uid == *lender)
            .map_or_else(String::new, |friend| friend.alias.clone())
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
    candidate["slot"]["assistInfo"]["alias"] = Value::String(alias);
    args["candidate"] = candidate;
    execute(&ctx, now, "setChessPoolAssist", args).await
}

async fn execute(
    ctx: &PostContext<'_>,
    now: i64,
    action: &'static str,
    mut args: Value,
) -> PlayerResponse {
    match action {
        "syncInfo" | "queryMatch" => args["serverAddress"] = json!(ctx.state.autochess_address(ctx.host)),
        // 组队和重连须下发本实例地址，不能沿用房主或重启前的地址。
        "createTeam" | "joinTeam" | "startMatch" | "getSceneInfo" => {
            let Some(address) = ctx.state.autochess_address(ctx.host) else {
                return service_unavailable();
            };
            args["serverAddress"] = json!(address);
        }
        _ => {}
    }
    if ctx.endpoint.path.starts_with("/activity/autochessSeason/") {
        args["legacySeason"] = json!(true);
    }
    if matches!(action, "createTeam" | "joinTeam" | "startMatch") {
        args["releaseHint"] = json!(ctx.state.observed_build(&ctx.uid));
    }
    args["phaseNow"] = json!(ctx.clock.phase_time_seconds());
    let out = send_to_shard(&ctx.state, &ctx.uid, now, AutoChess { action, args }).await;
    shard_reply(out, 200)
}

async fn assist_candidate(
    state: &ServerState,
    uid: &str,
    now: i64,
    args: &Value,
    system: bool,
) -> Result<Value, PlayerResponse> {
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
) -> Result<Vec<Value>, PlayerResponse> {
    let friends = state.social.read(|social| {
        social.friends(uid).iter().filter(|friend| friend.uid != uid)
            .map(|friend| (friend.uid.clone(), friend.alias.clone(), friend.star))
            .collect::<Vec<_>>()
    });
    let registered = state.router.registered_social_ids().ok_or_else(service_unavailable)?;
    let excluded = friends.iter().map(|(id, _, _)| id.as_str()).chain(std::iter::once(uid));
    let public = select_strangers(&registered, excluded, 0, 20);
    let candidates = friends
        .iter()
        .map(|(id, alias, star)| (id, true, alias.as_str(), *star))
        .chain(public.map(|uid| (uid, false, "", false)));
    let mut entries = Vec::new();
    for (lender, friend, alias, star) in candidates {
        let mut candidate = assist_candidate(state, lender, now, query, false).await?;
        if let Some(entry) = candidate.get_mut("entry") {
            entry["aliasName"] = json!(alias);
            entry["isFriend"] = json!(friend);
            entry["canRequestFriend"] = json!(!friend);
            entry["isStarFriend"] = json!(star);
            entries.push(entry.take());
        }
    }
    if entries.is_empty() {
        let mut candidate = assist_candidate(state, uid, now, query, true).await?;
        if let Some(entry) = candidate.get_mut("entry") {
            entries.push(entry.take());
        }
    }
    Ok(entries)
}
