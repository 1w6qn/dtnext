use dtnext_contract::request;
use dtnext_rules::multiplay::Action;
use dtnext_shard::player_ops::multiplay::Multiplay;
use serde_json::{Map, Value, json};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, json_ok, json_value, send_to_shard, service_unavailable};
use crate::state::ServerState;

use crate::multiplay::RoomCommand;

async fn room_command(
    gateway: &crate::multiplay::Gateway,
    request: RoomCommand,
) -> Result<Value, PlayerResponse> {
    gateway
        .dispatch(request)
        .await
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
    admission(&ctx, now, request.activity_id, Admission::Create {
        stage: request.stage_id,
        position: request.pos as i32,
        public: request.is_public == 1,
    }).await
}

pub(crate) async fn join_team(
    ctx: PostContext<'_>,
    request: request::Act17D1JoinTeamRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    admission(&ctx, now, request.activity_id, Admission::Join(request.team_id)).await
}

pub(crate) async fn get_friend_team_list(
    ctx: PostContext<'_>,
    request: request::Act17D1GetFriendTeamListRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    lobby_status(&ctx, now, request.activity_id, Action::GetFriendTeamList, false).await
}

pub(crate) async fn start_match(
    ctx: PostContext<'_>,
    request: request::StartMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let Value::Array(pairs) = request.match_pair_list else {
        return bad_request();
    };
    admission(&ctx, now, request.activity_id, Admission::Match(pairs)).await
}

pub(crate) async fn query_match(
    ctx: PostContext<'_>,
    request: request::QueryMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    lobby_status(&ctx, now, request.activity_id, Action::QueryMatch, request.need_leave == Some(1)).await
}

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    request: request::Act17D1BattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let mut args = json!({"activityId": request.activity_id, "sceneId": request.scene_id});
    let Ok(battle) = ctx.state.multiplay
        .battle_start(ctx.uid.clone(), request.activity_id, request.scene_id)
        .await
    else {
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
    if request.data.trim().is_empty() {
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

async fn command_fields(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: Action,
    args: Value,
) -> Result<Map<String, Value>, PlayerResponse> {
    let result = send_to_shard(state, uid, now, Multiplay { action, args }).await;
    super::decode_reply(result, Some("无效的罗德岛防御协议分片响应"))
}

enum Admission {
    Create { stage: String, position: i32, public: bool },
    Join(String),
    Match(Vec<Value>),
}

async fn admission(ctx: &PostContext<'_>, now: i64, activity: String, request: Admission) -> PlayerResponse {
    let state = ctx.state.as_ref();
    let uid = ctx.uid.as_str();
    let action = match request {
        Admission::Create { .. } => Action::CreateTeam,
        Admission::Join(_) => Action::JoinTeam,
        Admission::Match(_) => Action::StartMatch,
    };
    let gateway = &state.multiplay;
    let policy = &state.multiplay_policy;
    if activity == dtnext_rules::multiplay::ID
        && (policy.close
            || policy.forbidden_for(uid, now) != 0
            || (policy.match_close && action == Action::StartMatch))
    {
        let mut fields = json!({"result":1,"playerDataDelta":{"modified":{},"deleted":{}}});
        if action != Action::StartMatch {
            fields["team"] = Value::Null;
        }
        return json_value(fields);
    }
    let address = if matches!(action, Action::CreateTeam | Action::StartMatch) {
        let Some(address) = gateway.address(ctx.host) else {
            return service_unavailable();
        };
        address
    } else {
        String::new()
    };
    let args = json!({"activityId": activity});
    let mut fields = match command_fields(state, uid, now, action, args).await {
        Ok(fields) => fields,
        Err(response) => return response,
    };
    let mut packet = match fields.get("result").and_then(Value::as_i64) {
        Some(result) if result != 0 => json!({"result": result, "team": null}),
        Some(_) => {
            let Some(profile) = fields.remove("profile") else {
                return service_unavailable();
            };
            let Some(eligible) = fields.remove("eligible") else {
                return service_unavailable();
            };
            match request {
                Admission::Create { stage, position, public } => {
                    if stage_eligible(&eligible[&stage]) {
                        match room_command(
                            gateway,
                            RoomCommand::Create {
                                uid: uid.to_owned(),
                                activity,
                                address,
                                profile,
                                stage,
                                position,
                                public,
                            },
                        )
                        .await
                        {
                            Ok(packet) => packet,
                            Err(response) => return response,
                        }
                    } else {
                        json!({"result": 3, "team": null})
                    }
                }
                Admission::Join(team) => match room_command(
                    gateway,
                    RoomCommand::Join {
                        uid: uid.to_owned(),
                        activity,
                        team,
                        profile,
                        eligible,
                    },
                )
                .await
                {
                    Ok(packet) => packet,
                    Err(response) => return response,
                },
                Admission::Match(mut pairs) => {
                    pairs.retain(|pair| {
                        matches!(pair["position"].as_i64(), Some(1 | 2))
                            && pair["stage"].as_str().is_some_and(|stage| stage_eligible(&eligible[stage]))
                    });
                    if pairs.is_empty() {
                        json!({"result": 3})
                    } else {
                        match room_command(
                            gateway,
                            RoomCommand::Queue {
                                uid: uid.to_owned(),
                                activity,
                                address,
                                profile,
                                pairs: Value::Array(pairs),
                            },
                        )
                        .await
                        {
                            Ok(packet) => packet,
                            Err(response) => return response,
                        }
                    }
                }
            }
        }
        None => return service_unavailable(),
    };
    fields.retain(|key, _| matches!(key.as_str(), "playerDataDelta" | "pushMessage"));
    fields.insert("result".into(), packet["result"].take());
    if matches!(action, Action::StartMatch) {
        if let Some(debug) = packet.get_mut("debug") {
            fields.insert("debug".into(), debug.take());
        }
    } else {
        fields.insert("team".into(), packet["team"].take());
    }
    json_value(Value::Object(fields))
}

fn stage_eligible(stage: &Value) -> bool {
    stage["unlocked"] == true && stage["hasSquad"] == true
}

async fn lobby_status(
    ctx: &PostContext<'_>,
    now: i64,
    activity: String,
    action: Action,
    leave: bool,
) -> PlayerResponse {
    let state = ctx.state.as_ref();
    let uid = ctx.uid.as_str();
    let args = json!({"activityId": activity});
    let fields = match command_fields(state, uid, now, action, args).await {
        Ok(fields) => fields,
        Err(response) => return response,
    };
    let gateway = &state.multiplay;
    if matches!(action, Action::GetFriendTeamList) {
        let friend_ids = state.social.read(|social| social.friend_ids(uid));
        return match room_command(
            gateway,
            RoomCommand::Friends {
                activity,
                friends: friend_ids,
            },
        )
        .await
        {
            Ok(list) => json_value(json!({"list": list})),
            Err(response) => response,
        };
    }
    if let Some(result) = fields
        .get("result")
        .and_then(Value::as_i64)
        .filter(|&code| code != 0)
    {
        return json_value(json!({"result": result, "team": null}));
    }
    match room_command(
        gateway,
        RoomCommand::Query {
            uid: uid.to_owned(),
            activity,
            leave,
        },
    )
    .await
    {
        Ok(packet) => json_value(packet),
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
) -> PlayerResponse {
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
                    .social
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
            || state.multiplay.address(host).is_none();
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
    json_value(Value::Object(fields))
}
