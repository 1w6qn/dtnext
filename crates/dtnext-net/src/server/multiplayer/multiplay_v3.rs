use std::collections::BTreeMap;

use bytes::Bytes;
use dtnext_contract::request;
use dtnext_rules::multiplay_v3::Action;
use dtnext_shard::ShardResult;
use dtnext_shard::player_ops::multiplay::MultiplayV3;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};

use crate::bindings::PlayerResponse;
use crate::multiplay_v3::BattleStart;
use crate::server::PostContext;
use crate::server::{
    bad_request, json_ok, send_to_shard, service_unavailable, shard_reply, social,
};
use crate::state::ServerState;

type HttpResponse = Response<Full<Bytes>>;

pub(crate) async fn get_info(
    ctx: PostContext<'_>,
    request: request::ActMultiV3QueryGetInfoRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id});
    update_and_deliver(&ctx, now, Action::GetInfo, args).await
}

pub(crate) async fn set_squads(
    ctx: PostContext<'_>,
    request: request::ActMultiV3SetSquadRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({
        "activityId": request.activity_id,
        "modeType": request.mode_type,
        "prefer": request.prefer,
        "backup": request.backup,
    });
    player
        .execute(MultiplayV3 {
            action: Action::SetSquads,
            args,
        })
        .await
}

pub(crate) async fn set_buff(
    ctx: PostContext<'_>,
    request: request::ActMultiV3SetSquadEffectRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId": request.activity_id, "modeType": request.mode_type, "buffId": request.buff_id});
    player
        .execute(MultiplayV3 {
            action: Action::SetBuff,
            args,
        })
        .await
}

pub(crate) async fn unlock_buff(
    ctx: PostContext<'_>,
    request: request::ActMultiV3UnlockSquadEffectRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId": request.activity_id, "buffId": request.buff_id});
    player
        .execute(MultiplayV3 {
            action: Action::UnlockBuff,
            args,
        })
        .await
}

pub(crate) async fn change_title(
    ctx: PostContext<'_>,
    request: request::ActMultiV3ChangeTitleRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId": request.activity_id, "select": request.select});
    player
        .execute(MultiplayV3 {
            action: Action::ChangeTitle,
            args,
        })
        .await
}

pub(crate) async fn change_photo(
    ctx: PostContext<'_>,
    request: request::ActMultiV3ChangePhotoRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({
        "activityId": request.activity_id,
        "weekRewardId": request.week_reward_id,
        "templateId": request.template_id,
        "photoInstId": request.photo_inst_id,
    });
    player
        .execute(MultiplayV3 {
            action: Action::ChangePhoto,
            args,
        })
        .await
}

pub(crate) async fn commit_album(
    ctx: PostContext<'_>,
    request: request::ActMultiV3CommitAlbumRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId": request.activity_id, "weekRewardId": request.week_reward_id});
    player
        .execute(MultiplayV3 {
            action: Action::CommitAlbum,
            args,
        })
        .await
}

pub(crate) async fn guide_battle_start(
    ctx: PostContext<'_>,
    request: request::ActMultiV3GuideBattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId": request.activity_id, "stageId": request.stage_id});
    player
        .execute(MultiplayV3 {
            action: Action::GuideBattleStart,
            args,
        })
        .await
}

pub(crate) async fn guide_battle_finish(
    ctx: PostContext<'_>,
    request: request::ActMultiV3GuideBattleFinishRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({
        "activityId": request.activity_id,
        "data": request.data,
        "battleData": request.battle_data,
        "giveUp": request.give_up.unwrap_or(false),
        "normal": request.normal,
        "football": request.football,
        "defence": request.defence,
        "raft": request.raft,
    });
    player
        .execute(MultiplayV3 {
            action: Action::GuideBattleFinish,
            args,
        })
        .await
}

pub(crate) async fn create_team(
    ctx: PostContext<'_>,
    request: request::ActMultiV3CreateTeamRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id});
    lobby(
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
    request: request::ActMultiV3JoinTeamRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id, "teamId": request.team_id});
    lobby(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        now,
        ctx.host,
        Action::JoinTeam,
        args,
    )
    .await
}

pub(crate) async fn start_match(
    ctx: PostContext<'_>,
    request: request::ActMultiV3StartMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": request.activity_id, "option": request.option});
    lobby(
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
    request: request::ActMultiV3QueryMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let leave = match request.need_leave.unwrap_or(0) {
        0 => false,
        1 => true,
        _ => return bad_request(),
    };
    let args = json!({"activityId": request.activity_id, "needLeave": i32::from(leave)});
    lobby(
        ctx.state.as_ref(),
        ctx.uid.as_str(),
        now,
        ctx.host,
        Action::QueryMatch,
        args,
    )
    .await
}

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    request: request::ActMultiV3BattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let uid = ctx.uid.as_str();
    let state = ctx.state.as_ref();
    let args =
        match ctx
            .state
            .multiplay_v3()
            .start_battle(uid, &request.activity_id, &request.scene_id)
        {
            Some(battle) => battle_args(state, uid, &request.activity_id, &battle),
            None => json!({"activityId": request.activity_id, "sceneId": request.scene_id}),
        };
    player
        .execute(MultiplayV3 {
            action: Action::BattleStart,
            args,
        })
        .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    request: request::ActMultiV3BattleFinishRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let uid = ctx.uid.as_str();
    let args = match ctx
        .state
        .multiplay_v3()
        .finish_battle(uid, &request.activity_id)
    {
        Some(finish) => {
            let mut args = battle_args(
                ctx.state.as_ref(),
                uid,
                &request.activity_id,
                &finish.battle,
            );
            args["outcome"] = finish.outcome;
            args
        }
        None => json!({"activityId": request.activity_id}),
    };
    update_and_deliver(&ctx, now, Action::BattleFinish, args).await
}

pub(crate) async fn report(
    ctx: PostContext<'_>,
    request: request::ActMultiV3ReportPartnerRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let uid = ctx.uid.as_str();
    let scene_id = ctx
        .state
        .multiplay_v3()
        .finish_battle(uid, &request.activity_id)
        .map(|finish| finish.battle.scene_id);
    let args =
        json!({"activityId": request.activity_id, "sceneId": scene_id, "reasons": request.reasons});
    player
        .execute(MultiplayV3 {
            action: Action::Report,
            args,
        })
        .await
}

pub(crate) async fn settle_like(
    ctx: PostContext<'_>,
    request: request::ActMultiV3LikePartnerRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let scene_id = ctx
        .state
        .multiplay_v3()
        .finish_battle(ctx.uid.as_str(), &request.activity_id)
        .map(|finish| finish.battle.scene_id);
    let args = json!({"activityId": request.activity_id, "sceneId": scene_id});
    update_and_deliver(&ctx, now, Action::SettleLike, args).await
}

async fn update_and_deliver(
    ctx: &PostContext<'_>,
    now: i64,
    action: Action,
    args: Value,
) -> PlayerResponse {
    let out = command(&ctx.state, &ctx.uid, now, action, args).await;
    if matches!(out, Some(Ok(_)))
        && social::social_drain(&ctx.state, &ctx.uid, now)
            .await
            .is_err()
    {
        tracing::warn!(uid = %ctx.uid, "multiplay V3 social delivery deferred");
    }
    shard_reply(out, 200)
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
    send_to_shard(state, uid, now, MultiplayV3 {
        action,
        args,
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
        Some(Ok(reply)) => dtnext_json::from_slice(&reply.bytes).map_err(|error| {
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
