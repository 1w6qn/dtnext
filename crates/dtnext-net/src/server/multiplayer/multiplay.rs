use bytes::Bytes;
use dtnext_contract::request;
use dtnext_rules::multiplay::Action;
use dtnext_shard::ShardResult;
use dtnext_shard::player_ops::multiplay::Multiplay;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, json_ok, send_to_shard, service_unavailable, shard_reply};
use crate::state::ServerState;

use crate::multiplay::RoomCommand;
type HttpResponse = Response<Full<Bytes>>;

fn room_command(
    gateway: &crate::multiplay::Gateway,
    request: RoomCommand,
) -> Result<Value, HttpResponse> {
    gateway
        .dispatch(request)
        .map_err(|_| service_unavailable())
}

pub(in crate::server) const UPLOAD_BODY_LIMIT: usize = 1024 * 1024;

pub(crate) async fn copy_squad(
    ctx: PostContext<'_>,
    request: request::Act17D1CopySquadRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId": request.activity_id, "stageGroupId": request.stage_group_id});
    player
        .execute(Multiplay {
            action: Action::CopySquad,
            args,
        })
        .await
}

pub(crate) async fn squad_formation(
    ctx: PostContext<'_>,
    request: request::Act17D1EditSquadRequest,
) -> PlayerResponse {
    let player = ctx.player();
    if !request.slots.is_array() {
        return bad_request();
    }
    let args = json!({
        "activityId": request.activity_id,
        "stageGroupId": request.stage_group_id,
        "index": request.index,
        "slots": request.slots,
    });
    player
        .execute(Multiplay {
            action: Action::SquadFormation,
            args,
        })
        .await
}

pub(crate) async fn set_squad_name(
    ctx: PostContext<'_>,
    request: request::Act17D1RenameSquadRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({
        "activityId": request.activity_id,
        "stageGroupId": request.stage_group_id,
        "index": request.index,
        "name": request.name,
    });
    player
        .execute(Multiplay {
            action: Action::SetSquadName,
            args,
        })
        .await
}

pub(crate) async fn create_team(
    ctx: PostContext<'_>,
    request: request::Act17D1CreateTeamRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    if !matches!(request.pos, 1 | 2) || !matches!(request.is_public, 0 | 1) {
        return bad_request();
    }
    let args = json!({
        "activityId": request.activity_id,
        "stageId": request.stage_id,
        "pos": request.pos,
        "isPublic": request.is_public,
    });
    admission(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        now,
        ctx.host,
        Action::CreateTeam,
        args,
    )
    .await
}

pub(crate) async fn join_team(
    ctx: PostContext<'_>,
    request: request::Act17D1JoinTeamRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id, "teamId": request.team_id});
    admission(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        now,
        ctx.host,
        Action::JoinTeam,
        args,
    )
    .await
}

pub(crate) async fn get_friend_team_list(
    ctx: PostContext<'_>,
    request: request::Act17D1GetFriendTeamListRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id});
    lobby_status(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        now,
        Action::GetFriendTeamList,
        args,
    )
    .await
}

pub(crate) async fn start_match(
    ctx: PostContext<'_>,
    request: request::StartMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    if !request.match_pair_list.is_array() {
        return bad_request();
    }
    let args = json!({
        "activityId": request.activity_id,
        "matchPairList": request.match_pair_list,
    });
    admission(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        now,
        ctx.host,
        Action::StartMatch,
        args,
    )
    .await
}

pub(crate) async fn query_match(
    ctx: PostContext<'_>,
    request: request::QueryMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let need_leave = request.need_leave.unwrap_or(0);
    if !matches!(need_leave, 0 | 1) {
        return bad_request();
    }
    let args = json!({"activityId": request.activity_id, "needLeave": need_leave});
    lobby_status(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        now,
        Action::QueryMatch,
        args,
    )
    .await
}

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    request: request::Act17D1BattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let uid = ctx.uid.as_str();
    let mut args = json!({"activityId": request.activity_id, "sceneId": request.scene_id});
    let battle = match room_command(
        ctx.state.multiplay(),
        RoomCommand::Battle {
            uid: uid.to_owned(),
            activity: request.activity_id,
            scene: request.scene_id,
        },
    ) {
        Ok(value) => serde_json::from_value::<Option<crate::multiplay::BattleStart>>(value),
        Err(response) => return response,
    };
    let Ok(battle) = battle else {
        return service_unavailable();
    };
    if let Some(battle) = battle {
        args["sceneId"] = json!(battle.scene_id);
        args["stageId"] = json!(battle.stage_id);
        args["partnerUid"] = json!(battle.partner_uid);
        args["startedAt"] = json!(battle.started_at);
    }
    player
        .execute(Multiplay {
            action: Action::BattleStart,
            args,
        })
        .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    request: request::Act17D1BattleFinishRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id});
    status(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        now,
        ctx.host,
        Action::BattleFinish,
        args,
    )
    .await
}

pub(crate) async fn get_forbidden_status(
    ctx: PostContext<'_>,
    request: request::Act17D1GetForbiddenStatusRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id});
    status(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        now,
        ctx.host,
        Action::GetForbiddenStatus,
        args,
    )
    .await
}

pub(crate) async fn upload_client_log(
    ctx: PostContext<'_>,
    request: request::UploadLogRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let uid = ctx.uid.as_str();
    let state = ctx.state.as_ref();
    if request.scene_id.is_empty() || request.scene_id.len() > 128 || request.data.trim().is_empty()
    {
        return bad_request();
    }
    let Some(sink) = &state.multiplay_client_logs else {
        return service_unavailable();
    };
    let args = json!({"activityId": request.activity_id, "sceneId": request.scene_id});
    if let Err(response) = command_fields(state, uid, now, Action::UploadClientLog, args).await {
        return response;
    }
    if !sink
        .save(uid, request.activity_id, request.scene_id, request.data)
        .await
    {
        return service_unavailable();
    }
    json_ok(dtnext_contract::response::multiplay_upload_client_log_body(
        b"\"modified\":{},\"deleted\":{}",
        None,
    ))
}

async fn command(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: Action,
    args: Value,
) -> Option<ShardResult> {
    send_to_shard(state, uid, now, Multiplay {
        action,
        args,
    })
    .await
}

async fn command_fields(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: Action,
    args: Value,
) -> Result<Map<String, Value>, HttpResponse> {
    match command(state, uid, now, action, args).await {
        Some(Ok(reply)) => dtnext_json::from_slice(&reply.bytes).map_err(|error| {
            tracing::error!(%error, "无效的罗德岛防御协议分片响应");
            service_unavailable()
        }),
        result => Err(shard_reply(result, 200)),
    }
}

async fn admission(
    state: &ServerState,
    uid: &str,
    now: i64,
    host: &str,
    action: Action,
    args: Value,
) -> HttpResponse {
    let gateway = state.multiplay();
    let policy = &state.multiplay_policy;
    if args["activityId"] == dtnext_rules::multiplay::ID
        && (policy.close
            || policy.forbidden_for(uid, now) != 0
            || (policy.match_close && action == Action::StartMatch))
    {
        let mut fields = json!({"result":1,"playerDataDelta":{"modified":{},"deleted":{}}});
        if action != Action::StartMatch {
            fields["team"] = Value::Null;
        }
        return value_response(fields);
    }
    let address = if matches!(action, Action::CreateTeam | Action::StartMatch) {
        let Some(address) = gateway.address(host) else {
            return service_unavailable();
        };
        address
    } else {
        String::new()
    };
    let mut fields = match command_fields(state, uid, now, action, args.clone()).await {
        Ok(fields) => fields,
        Err(response) => return response,
    };
    let packet = match fields.get("result").and_then(Value::as_i64) {
        Some(result) if result != 0 => json!({"result": result, "team": null}),
        Some(_) => {
            let Some(profile) = fields.remove("profile") else {
                return service_unavailable();
            };
            let Some(eligible) = fields.remove("eligible") else {
                return service_unavailable();
            };
            let activity = args["activityId"].as_str().unwrap_or_default();
            match action {
                Action::CreateTeam => {
                    let stage = args["stageId"].as_str().unwrap_or_default();
                    if stage_eligible(&eligible[stage]) {
                        match room_command(
                            gateway,
                            RoomCommand::Create {
                                uid: uid.to_owned(),
                                activity: activity.to_owned(),
                                address,
                                profile,
                                stage: stage.to_owned(),
                                position: args["pos"].as_i64().unwrap_or_default() as i32,
                                public: args["isPublic"].as_i64() == Some(1),
                            },
                        )
                        {
                            Ok(packet) => packet,
                            Err(response) => return response,
                        }
                    } else {
                        json!({"result": 3, "team": null})
                    }
                }
                Action::JoinTeam => match room_command(
                    gateway,
                    RoomCommand::Join {
                        uid: uid.to_owned(),
                        activity: activity.to_owned(),
                        team: args["teamId"].as_str().unwrap_or_default().to_owned(),
                        profile,
                        eligible,
                    },
                )
                {
                    Ok(packet) => packet,
                    Err(response) => return response,
                },
                Action::StartMatch => {
                    let pairs: Vec<_> = args["matchPairList"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|pair| {
                            matches!(pair["position"].as_i64(), Some(1 | 2))
                                && pair["stage"]
                                    .as_str()
                                    .is_some_and(|stage| stage_eligible(&eligible[stage]))
                        })
                        .cloned()
                        .collect();
                    if pairs.is_empty() {
                        json!({"result": 3})
                    } else {
                        match room_command(
                            gateway,
                            RoomCommand::Queue {
                                uid: uid.to_owned(),
                                activity: activity.to_owned(),
                                address,
                                profile,
                                pairs: Value::Array(pairs),
                            },
                        )
                        {
                            Ok(packet) => packet,
                            Err(response) => return response,
                        }
                    }
                }
                _ => return bad_request(),
            }
        }
        None => return service_unavailable(),
    };
    fields.retain(|key, _| matches!(key.as_str(), "playerDataDelta" | "pushMessage"));
    fields.insert("result".into(), packet["result"].clone());
    if matches!(action, Action::StartMatch) {
        if let Some(debug) = packet.get("debug") {
            fields.insert("debug".into(), debug.clone());
        }
    } else {
        fields.insert("team".into(), packet["team"].clone());
    }
    value_response(Value::Object(fields))
}

fn stage_eligible(stage: &Value) -> bool {
    stage["unlocked"] == true && stage["hasSquad"] == true
}

async fn lobby_status(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: Action,
    args: Value,
) -> HttpResponse {
    let fields = match command_fields(state, uid, now, action, args.clone()).await {
        Ok(fields) => fields,
        Err(response) => return response,
    };
    let activity = args["activityId"].as_str().unwrap_or_default();
    let gateway = state.multiplay();
    if matches!(action, Action::GetFriendTeamList) {
        let friend_ids = state.social().read(|social| social.friend_ids(uid));
        return match room_command(
            gateway,
            RoomCommand::Friends {
                activity: activity.to_owned(),
                friends: friend_ids,
            },
        )
        {
            Ok(list) => value_response(json!({"list": list})),
            Err(response) => response,
        };
    }
    if let Some(result) = fields
        .get("result")
        .and_then(Value::as_i64)
        .filter(|&code| code != 0)
    {
        return value_response(json!({"result": result, "team": null}));
    }
    match room_command(
        gateway,
        RoomCommand::Query {
            uid: uid.to_owned(),
            activity: activity.to_owned(),
            leave: args["needLeave"].as_i64() == Some(1),
        },
    )
    {
        Ok(packet) => value_response(packet),
        Err(response) => response,
    }
}

async fn status(
    state: &ServerState,
    uid: &str,
    now: i64,
    host: &str,
    action: Action,
    args: Value,
) -> HttpResponse {
    let mut fields = match command_fields(state, uid, now, action, args).await {
        Ok(fields) => fields,
        Err(response) => return response,
    };
    if matches!(action, Action::BattleFinish) {
        let partner_uid = fields.remove("partnerUid");
        let is_friend = partner_uid
            .as_ref()
            .and_then(Value::as_str)
            .is_some_and(|partner| {
                state
                    .social()
                    .read(|social| social.has_friend(uid, partner))
            });
        fields.insert("isFriend".into(), json!(is_friend));
    } else {
        let policy = &state.multiplay_policy;
        let closed = fields
            .get("multiplayerClose")
            .and_then(Value::as_bool)
            .unwrap_or(true)
            || policy.close
            || state.multiplay().address(host).is_none();
        return json_ok(
            dtnext_contract::response::multiplay_get_forbidden_status_body(
                fields.get("frozen").and_then(Value::as_i64).unwrap_or(0),
                policy.forbidden_for(uid, now),
                closed,
                closed || policy.match_close,
                state.multiplay_client_logs.is_none(),
            ),
        );
    }
    value_response(Value::Object(fields))
}

fn value_response(value: Value) -> HttpResponse {
    json_ok(value.to_string().into_bytes())
}
