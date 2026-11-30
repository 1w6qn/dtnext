use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_rules::autochess::chess_pool::system_assist_chess_id;
use dtnext_shard::ShardRequest;
use http_body_util::Full;
use hyper::Response;
use serde_json::{json, Value};

use super::{bad_request, send_to_shard, service_unavailable, shard_reply};
use crate::state::ServerState;

pub(super) fn invite_activity<'a>(kind: Option<&str>, id: Option<&'a str>) -> Option<&'a str> {
    if matches!(kind, Some("ACTIVITY" | "0")) {
        id.filter(|id| dtnext_rules::autochess::data::is_legacy_activity(id)
            || *id == dtnext_rules::autochess::data::ACTIVITY_ID)
    } else {
        None
    }
}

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
    let result = send_to_shard(state, uid, |reply| ShardRequest::AutoChess {
        uid: uid.to_owned(),
        now,
        action,
        args,
        reply,
    }).await;
    shard_reply(result, 200)
}

pub(super) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    host: &str,
    legacy_season: bool,
) -> Result<Response<Full<Bytes>>, Infallible> {
    macro_rules! parse {
        ($request:ty) => {
            match <$request>::parse(body) {
                Ok(request) => request,
                Err(_) => return Ok(bad_request()),
            }
        };
    }
    let now = clock.server_time_seconds();
    let (action, mut args) = match handler {
        Handler::AutoChessSyncInfo => {
            let request = parse!(request::ActAutoChessSyncInfoRequest);
            ("syncInfo", json!({"actId": request.act_id}))
        }
        Handler::AutoChessSeasonSyncInfo => {
            let request = parse!(request::ActAutoChessSyncInfoRequest);
            (
                "syncInfo",
                json!({"actId": request.act_id, "serverAddress": state.autochess_address(host)}),
            )
        }
        Handler::AutoChessCreateTeam => {
            let request = parse!(request::AutoChessCreateTeamRequest);
            let Some(server_address) = state.autochess_address(host) else {
                return Ok(service_unavailable());
            };
            (
                "createTeam",
                json!({
                    "activityId": request.activity_id,
                    "modeId": request.mode_id,
                    "matchOpt": request.match_opt,
                    "matchFlag": request.match_flag,
                    "serverAddress": server_address,
                }),
            )
        }
        Handler::AutoChessJoinTeam => {
            let request = parse!(request::AutoChessJoinTeamRequest);
            (
                "joinTeam",
                json!({
                    "activityId":request.activity_id, "teamId":request.team_id,
                    "serverAddress":state.autochess_address(host),
                }),
            )
        }
        Handler::AutoChessStartMatch => {
            let request = parse!(request::AutoChessStartMatchRequest);
            let Some(address) = state.autochess_address(host) else {
                return Ok(service_unavailable());
            };
            (
                "startMatch",
                json!({
                    "activityId":request.activity_id, "option":request.option, "serverAddress":address,
                }),
            )
        }
        Handler::AutoChessQueryMatch => {
            let request = parse!(request::AutoChessQueryMatchRequest);
            (
                "queryMatch",
                json!({"activityId":request.activity_id, "needLeave":request.need_leave}),
            )
        }
        Handler::AutoChessGetSceneInfo => {
            let request = parse!(request::ActAutoChessGetSceneInfoRequest);
            (
                "getSceneInfo",
                json!({
                    "actId": request.act_id,
                    "gameId": request.game_id,
                    "serverAddress": state.autochess_address(host),
                }),
            )
        }
        Handler::AutoChessQuitGame => {
            let request = parse!(request::AutoChessQuitGameRequest);
            (
                "quitGame",
                json!({"activityId": request.activity_id, "gameId": request.game_id}),
            )
        }
        Handler::AutoChessQuitSingleGame => {
            let request = parse!(request::AutoChessQuitSingleGameRequest);
            (
                "quitSingleGame",
                json!({"activityId": request.activity_id, "sceneId": request.scene_id}),
            )
        }
        Handler::AutoChessSetChessPoolDeploy => {
            let request = parse!(request::AutoChessSetChessPoolDeployRequest);
            (
                "setChessPoolDeploy",
                json!({"actId": request.act_id, "chessPool": request.chess_pool}),
            )
        }
        Handler::AutoChessSetChessPoolDiyChar => {
            let request = parse!(request::AutoChessSetChessPoolDiyCharRequest);
            (
                "setChessPoolDiyChar",
                json!({"actId": request.act_id, "diyChessPool": request.diy_chess_pool}),
            )
        }
        Handler::AutoChessGetFriendCharAssistList => {
            let request = parse!(request::AutoChessGetFriendAssistListRequest);
            if request.char_id.is_empty() {
                return Ok(bad_request());
            }
            let lookup = json!({
                "actId": request.act_id,
                "charId": request.char_id,
                "legacySeason": legacy_season,
            });
            let entries = match assist_list(state, uid, now, &lookup).await {
                Ok(entries) => entries,
                Err(response) => return Ok(response),
            };
            (
                "getFriendCharAssistList",
                json!({"actId": request.act_id, "assistList": entries}),
            )
        }
        Handler::AutoChessSetChessPoolAssist => {
            let request = parse!(request::AutoChessSetFriendAssistRequest);
            let lender = &request.assist_uid;
            let system_chess_id = system_assist_chess_id(lender);
            let system = system_chess_id.is_some();
            if lender == uid
                || system_chess_id.is_some_and(|id| id != request.assist_chess_id)
                || (!system && !state.autochess_uid_is_valid(lender))
                || request.assist_chess_id.is_empty()
            {
                return Ok(bad_request());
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
                "legacySeason": legacy_season,
            });
            let lookup = if system {
                assist_candidate(state, uid, now, &args, true).await
            } else {
                assist_candidate(state, lender, now, &args, false).await
            };
            let mut candidate = match lookup {
                Ok(candidate) if candidate["slot"].is_object() => candidate,
                Ok(_) => return Ok(bad_request()),
                Err(response) => return Ok(response),
            };
            candidate["slot"]["assistInfo"]["alias"] = json!(alias);
            args["candidate"] = candidate;
            ("setChessPoolAssist", args)
        }
        Handler::AutoChessRemoveChessPoolChar => {
            let request = parse!(request::AutoChessRemoveChessPoolCharRequest);
            (
                "removeChessPoolChar",
                json!({"actId": request.act_id, "chessId": request.chess_id}),
            )
        }
        Handler::AutoChessStartGuideBattle => {
            let request = parse!(request::AutoChessTrainingBattleStartRequest);
            (
                "startGuideBattle",
                json!({"activityId": request.activity_id, "stageId": request.stage_id}),
            )
        }
        Handler::AutoChessFinishGuideBattle => {
            let request = parse!(request::AutoChessTrainingBattleFinishRequest);
            (
                "finishGuideBattle",
                json!({
                    "activityId": request.activity_id, "data": request.data, "battleData": request.battle_data,
                }),
            )
        }
        Handler::AutoChessMultiBattleStart => {
            let request = parse!(request::AutoChessMultiBattleStartRequest);
            (
                "multiBattleStart",
                json!({"activityId": request.activity_id, "sceneId": request.scene_id}),
            )
        }
        Handler::AutoChessMultiBattleFinish => {
            let request = parse!(request::AutoChessMultiBattleFinishRequest);
            (
                "multiBattleFinish",
                json!({
                    "activityId": request.activity_id,
                    "sceneId": request.scene_id,
                    "data": request.data,
                    "battleData": request.battle_data,
                }),
            )
        }
        Handler::AutoChessSettleGame => {
            let request = parse!(request::AutoChessSettleGameRequest);
            (
                "settleGame",
                json!({"activityId": request.activity_id, "quitBattle": request.quit_battle}),
            )
        }
        Handler::AutoChessSettleLike => {
            let request = parse!(request::AutoChessSettleLikeRequest);
            (
                "settleLike",
                json!({"activityId": request.activity_id, "uid":request.uid}),
            )
        }
        Handler::AutoChessSeasonReport => {
            let request = parse!(request::ActivityReportPlayerRequest);
            (
                "report",
                json!({
                    "activityId": request.activity_id, "uid": request.uid, "reasons": request.reasons,
                }),
            )
        }
        Handler::AutoChessGetGoodList => {
            let request = parse!(request::TemplateGetGoodListRequest);
            ("getGoodList", json!({"shopId": request.shop_id}))
        }
        Handler::AutoChessBuyGood => {
            let request = parse!(request::TemplateBuyGoodRequest);
            (
                "buyGood",
                json!({"shopId": request.shop_id, "goodId": request.good_id, "count": request.count}),
            )
        }
        Handler::AutoChessRecvAccumulativePrize => {
            let request = parse!(request::TemplateRecvAccumulativePrizeRequest);
            ("recvAccumulativePrize", json!({"shopId": request.shop_id}))
        }
        Handler::AutoChessChooseSkin => {
            let request = parse!(request::AutoChessChooseSkinRequest);
            ("chooseSkin", json!({"skinId": request.skin_id}))
        }
        Handler::AutoChessChooseSkinVoice => {
            let request = parse!(request::AutoChessChooseSkinVoiceRequest);
            (
                "chooseSkinVoice",
                json!({"skinId": request.skin_id, "voiceLan": request.voice_lan}),
            )
        }
        _ => return Ok(bad_request()),
    };
    if legacy_season {
        args["legacySeason"] = json!(true);
    }
    // Keep selection and availability on the calendar clock. Only the first
    // room deadline shares the continuously advancing socket clock.
    if action == "createTeam" {
        args["phaseNow"] = json!(clock.for_realtime_phases().server_time_seconds());
    }
    let uid_for_shard = uid.to_string();
    let result = send_to_shard(state, uid, |reply| ShardRequest::AutoChess {
        uid: uid_for_shard,
        now,
        action,
        args,
        reply,
    })
    .await;
    Ok(shard_reply(result, 200))
}

async fn assist_candidate(
    state: &ServerState,
    uid: &str,
    now: i64,
    args: &Value,
    system: bool,
) -> Result<Value, Response<Full<Bytes>>> {
    let result = send_to_shard(state, uid, |reply| ShardRequest::AutoChess {
        uid: uid.to_owned(),
        now,
        action: if system { "systemAssistCandidate" } else { "assistCandidate" },
        args: args.clone(),
        reply,
    })
    .await;
    match result {
        Some(Ok(reply)) => serde_json::from_slice(&reply.bytes).map_err(|_| service_unavailable()),
        other => Err(shard_reply(other, 200)),
    }
}

async fn assist_list(
    state: &ServerState,
    uid: &str,
    now: i64,
    query: &Value,
) -> Result<Vec<Value>, Response<Full<Bytes>>> {
    let mut friends = state.social().read(|social| social.friends(uid));
    friends.retain(|friend| friend.uid != uid);
    let public = super::social_routes::social_player_ids(state)
        .await?
        .into_iter()
        .filter(|candidate| {
            candidate != uid && !friends.iter().any(|friend| &friend.uid == candidate)
        })
        .take(20)
        .collect::<Vec<_>>();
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
