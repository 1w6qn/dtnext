use std::collections::BTreeMap;
use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_rules::multiplay_v3::Action;
use dtnext_shard::{ShardRequest, ShardResult};
use http_body_util::Full;
use hyper::Response;
use serde_json::{json, Map, Value};

use super::{bad_request, json_ok, send_to_shard, service_unavailable, shard_reply};
use crate::multiplay_v3::BattleStart;
use crate::state::ServerState;

type HttpResponse = Response<Full<Bytes>>;

pub(super) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    host: &str,
) -> Result<HttpResponse, Infallible> {
    macro_rules! parse {
        ($request:ident) => {
            match request::$request::parse(body) {
                Ok(request) => request,
                Err(_) => return Ok(bad_request()),
            }
        };
    }

    let gateway = state.multiplay_v3();
    let now = clock.server_time_seconds();
    let (action, args) = match handler {
        Handler::MultiplayV3GetInfo => {
            let request = parse!(ActMultiV3QueryGetInfoRequest);
            (Action::GetInfo, json!({"activityId": request.activity_id}))
        }
        Handler::MultiplayV3SetSquads => {
            let request = parse!(ActMultiV3SetSquadRequest);
            (
                Action::SetSquads,
                json!({
                    "activityId": request.activity_id,
                    "modeType": request.mode_type,
                    "prefer": request.prefer,
                    "backup": request.backup,
                }),
            )
        }
        Handler::MultiplayV3SetBuff => {
            let request = parse!(ActMultiV3SetSquadEffectRequest);
            (
                Action::SetBuff,
                json!({"activityId": request.activity_id, "modeType": request.mode_type, "buffId": request.buff_id}),
            )
        }
        Handler::MultiplayV3UnlockBuff => {
            let request = parse!(ActMultiV3UnlockSquadEffectRequest);
            (
                Action::UnlockBuff,
                json!({"activityId": request.activity_id, "buffId": request.buff_id}),
            )
        }
        Handler::MultiplayV3ChangeTitle => {
            let request = parse!(ActMultiV3ChangeTitleRequest);
            (
                Action::ChangeTitle,
                json!({"activityId": request.activity_id, "select": request.select}),
            )
        }
        Handler::MultiplayV3ChangePhoto => {
            let request = parse!(ActMultiV3ChangePhotoRequest);
            (
                Action::ChangePhoto,
                json!({
                    "activityId": request.activity_id,
                    "weekRewardId": request.week_reward_id,
                    "templateId": request.template_id,
                    "photoInstId": request.photo_inst_id,
                }),
            )
        }
        Handler::MultiplayV3CommitAlbum => {
            let request = parse!(ActMultiV3CommitAlbumRequest);
            (
                Action::CommitAlbum,
                json!({"activityId": request.activity_id, "weekRewardId": request.week_reward_id}),
            )
        }
        Handler::MultiplayV3GuideBattleStart => {
            let request = parse!(ActMultiV3GuideBattleStartRequest);
            (
                Action::GuideBattleStart,
                json!({"activityId": request.activity_id, "stageId": request.stage_id}),
            )
        }
        Handler::MultiplayV3GuideBattleFinish => {
            let request = parse!(ActMultiV3GuideBattleFinishRequest);
            (
                Action::GuideBattleFinish,
                json!({
                    "activityId": request.activity_id,
                    "data": request.data,
                    "battleData": request.battle_data,
                    "giveUp": request.give_up.unwrap_or(false),
                    "normal": request.normal,
                    "football": request.football,
                    "defence": request.defence,
                    "raft": request.raft,
                }),
            )
        }
        Handler::MultiplayV3CreateTeam => {
            let request = parse!(ActMultiV3CreateTeamRequest);
            (
                Action::CreateTeam,
                json!({"activityId": request.activity_id}),
            )
        }
        Handler::MultiplayV3JoinTeam => {
            let request = parse!(ActMultiV3JoinTeamRequest);
            (
                Action::JoinTeam,
                json!({"activityId": request.activity_id, "teamId": request.team_id}),
            )
        }
        Handler::MultiplayV3StartMatch => {
            let request = parse!(ActMultiV3StartMatchRequest);
            (
                Action::StartMatch,
                json!({"activityId": request.activity_id, "option": request.option}),
            )
        }
        Handler::MultiplayV3QueryMatch => {
            let request = parse!(ActMultiV3QueryMatchRequest);
            let leave = match request.need_leave.unwrap_or(0) {
                0 => false,
                1 => true,
                _ => return Ok(bad_request()),
            };
            (
                Action::QueryMatch,
                json!({"activityId": request.activity_id, "needLeave": i32::from(leave)}),
            )
        }
        Handler::MultiplayV3BattleStart => {
            let request = parse!(ActMultiV3BattleStartRequest);
            let args = match gateway.start_battle(uid, &request.activity_id, &request.scene_id) {
                Some(battle) => battle_args(state, uid, &request.activity_id, &battle),
                None => json!({"activityId": request.activity_id, "sceneId": request.scene_id}),
            };
            (Action::BattleStart, args)
        }
        Handler::MultiplayV3BattleFinish => {
            let request = parse!(ActMultiV3BattleFinishRequest);
            let args = match gateway.finish_battle(uid, &request.activity_id) {
                Some(finish) => {
                    let mut args = battle_args(state, uid, &request.activity_id, &finish.battle);
                    args["outcome"] = finish.outcome;
                    args
                }
                None => json!({"activityId": request.activity_id}),
            };
            (Action::BattleFinish, args)
        }
        Handler::MultiplayV3Report => {
            let request = parse!(ActMultiV3ReportPartnerRequest);
            let scene_id = gateway
                .finish_battle(uid, &request.activity_id)
                .map(|finish| finish.battle.scene_id);
            (
                Action::Report,
                json!({"activityId": request.activity_id, "sceneId": scene_id, "reasons": request.reasons}),
            )
        }
        Handler::MultiplayV3SettleLike => {
            let request = parse!(ActMultiV3LikePartnerRequest);
            let scene_id = gateway
                .finish_battle(uid, &request.activity_id)
                .map(|finish| finish.battle.scene_id);
            (
                Action::SettleLike,
                json!({"activityId": request.activity_id, "sceneId": scene_id}),
            )
        }
        _ => return Ok(bad_request()),
    };

    let response = match action {
        Action::CreateTeam | Action::JoinTeam | Action::StartMatch | Action::QueryMatch => {
            lobby(state, uid, now, host, action, args).await
        }
        Action::SettleLike => settle_like(state, uid, now, args).await,
        _ => shard_reply(command(state, uid, now, action, args).await, 200),
    };
    Ok(response)
}

fn battle_args(state: &ServerState, uid: &str, activity: &str, battle: &BattleStart) -> Value {
    let is_friend = state
        .social()
        .read(|social| social.has_friend(uid, &battle.partner_uid));
    json!({
        "activityId": activity,
        "sceneId": battle.scene_id,
        "stageId": battle.stage_id,
        "modeId": battle.mode_id,
        "partnerUid": battle.partner_uid,
        "mentor": battle.mentor,
        "photoPlayers": battle.photo_players,
        "reverse": battle.reverse,
        "isFriend": is_friend,
    })
}

async fn command(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: Action,
    args: Value,
) -> Option<ShardResult> {
    send_to_shard(state, uid, |reply| ShardRequest::MultiplayV3 {
        uid: uid.to_owned(),
        now,
        action,
        args,
        reply,
    })
    .await
}

async fn command_json(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: Action,
    args: Value,
) -> Result<Map<String, Value>, HttpResponse> {
    match command(state, uid, now, action, args).await {
        Some(Ok(reply)) => serde_json::from_slice(&reply.bytes).map_err(|error| {
            tracing::error!(%error, "无效的促融共竞分片响应");
            service_unavailable()
        }),
        result => Err(shard_reply(result, 200)),
    }
}

async fn lobby(
    state: &ServerState,
    uid: &str,
    now: i64,
    host: &str,
    action: Action,
    args: Value,
) -> HttpResponse {
    let gateway = state.multiplay_v3();
    let address = if matches!(action, Action::CreateTeam | Action::StartMatch) {
        let Some(address) = gateway.address(host) else {
            return service_unavailable();
        };
        address
    } else {
        String::new()
    };

    let mut fields = match command_json(state, uid, now, action, args.clone()).await {
        Ok(fields) => fields,
        Err(response) => return response,
    };
    let activity = args["activityId"].as_str().unwrap_or_default();
    let rejection = fields
        .get("result")
        .and_then(Value::as_i64)
        .filter(|code| *code != 0);
    let packet = if let Some(result) = rejection {
        json!({"result": result, "team": null})
    } else if action == Action::QueryMatch {
        gateway.query(uid, activity, args["needLeave"].as_i64() == Some(1))
    } else {
        let Some(profile) = fields.remove("profile") else {
            return service_unavailable();
        };
        let Some(stages) = fields.remove("stages").and_then(|stages| {
            serde_json::from_value::<BTreeMap<String, Vec<String>>>(stages).ok()
        }) else {
            return service_unavailable();
        };
        if action == Action::JoinTeam {
            let team = args["teamId"].as_str().unwrap_or_default();
            gateway.join(uid, activity, team, profile, stages)
        } else if action == Action::CreateTeam {
            gateway.create(uid, activity, address, profile, stages)
        } else {
            gateway.queue(uid, activity, address, profile, stages, &args["option"])
        }
    };

    fields.retain(|key, _| matches!(key.as_str(), "playerDataDelta" | "pushMessage"));
    fields.insert("result".into(), packet["result"].clone());
    if action != Action::StartMatch {
        fields.insert("team".into(), packet["team"].clone());
    }
    json_ok(Value::Object(fields).to_string().into_bytes())
}

async fn settle_like(state: &ServerState, uid: &str, now: i64, args: Value) -> HttpResponse {
    let mut fields = match command_json(state, uid, now, Action::SettleLike, args).await {
        Ok(fields) => fields,
        Err(response) => return response,
    };
    if let Some(like) = fields.remove("like").filter(|like| !like.is_null()) {
        let Some(partner_uid) = like["partnerUid"].as_str().map(str::to_owned) else {
            return service_unavailable();
        };
        if partner_uid == uid || like["sourceUid"].as_str() != Some(uid) {
            return service_unavailable();
        }
        // 发送方的比赛记录先落盘。收件方以来源 uid 和场景幂等记账，重试无需复制点赞。
        let result = command(state, &partner_uid, now, Action::ReceiveLike, like).await;
        if !matches!(result, Some(Ok(_))) {
            return shard_reply(result, 200);
        }
    }
    json_ok(Value::Object(fields).to_string().into_bytes())
}

pub(super) fn invite_activity<'a>(
    state: &ServerState,
    kind: Option<&str>,
    id: Option<&'a str>,
) -> Option<&'a str> {
    if matches!(kind, Some("ACTIVITY" | "0")) {
        return id.filter(|activity| state.is_multiplay_v3(activity));
    }
    None
}

pub(super) async fn refresh_invites(
    state: &ServerState,
    uid: &str,
    activity: &str,
    now: i64,
) -> HttpResponse {
    let args = json!({"activityId": activity});
    shard_reply(
        command(state, uid, now, Action::InviteRefresh, args).await,
        200,
    )
}

pub(super) async fn send_invite(
    state: &ServerState,
    uid: &str,
    activity: &str,
    target: Option<&str>,
    now: i64,
) -> HttpResponse {
    let result = |code| {
        json_ok(dtnext_contract::response::invite_send_body(
            code,
            dtnext_contract::encode::EMPTY_DELTA,
        ))
    };
    let Some(target) = target.filter(|target| !target.is_empty() && *target != uid) else {
        return bad_request();
    };
    if !state.social().read(|social| social.has_friend(uid, target)) {
        return result(3);
    }
    let Some(team_id) = state.multiplay_v3().room_for_invite(uid, activity) else {
        return result(3);
    };
    if state.multiplay_v3().room_presence(target, activity).is_some() {
        return result(2);
    }
    let args = json!({"activityId": activity, "fromUid": uid, "teamId": team_id});
    match command_json(state, target, now, Action::InviteReceive, args).await {
        Ok(fields) => result(fields.get("result").and_then(Value::as_i64).unwrap_or(3)),
        Err(response) => response,
    }
}

pub(super) async fn process_invite(
    state: &ServerState,
    uid: &str,
    activity: &str,
    request: &request::ProcessInviteRequest,
    now: i64,
) -> HttpResponse {
    let (Some(from_uid), Some(index), Some(operate)) =
        (&request.from_uid, request.from_idx, request.operate)
    else {
        return bad_request();
    };
    let team_id = if operate == 1
        && state.social().read(|social| social.has_friend(uid, from_uid))
        && state.multiplay_v3().room_presence(uid, activity).is_none()
    {
        state.multiplay_v3().room_for_invite(from_uid, activity)
    } else {
        None
    };
    let args = json!({
        "activityId": activity,
        "fromUid": from_uid,
        "fromIdx": index,
        "operate": operate,
        "teamId": team_id,
    });
    shard_reply(
        command(state, uid, now, Action::InviteProcess, args).await,
        200,
    )
}

pub(super) async fn switch_invite_accept(
    state: &ServerState,
    uid: &str,
    activity: &str,
    operate: Option<i64>,
    now: i64,
) -> HttpResponse {
    let Some(operate) = operate else {
        return bad_request();
    };
    let args = json!({"activityId": activity, "operate": operate});
    shard_reply(
        command(state, uid, now, Action::InviteSwitch, args).await,
        200,
    )
}
