use std::collections::BTreeMap;

use dtnext_contract::request;
use dtnext_rules::multiplay_verify2::Action;
use dtnext_shard::player_ops::multiplay::MultiplayVerify2;
use serde_json::{Value, json};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, json_value, send_to_shard, service_unavailable};
use crate::multiplay_v3::BattleStart;
use super::multiplay_v3::LobbyRequest;

pub(crate) async fn get_info(
    ctx: PostContext<'_>,
    request: request::Act2VMultiQueryGetInfoRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId":request.activity_id});
    player
        .execute(MultiplayVerify2 {
            action: Action::GetInfo,
            args,
        })
        .await
}

pub(crate) async fn set_squads(
    ctx: PostContext<'_>,
    request: request::Act2VMultiSetSquadsRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId":request.activity_id,"preferSlots":request.prefer_slots,"backupSlots":request.backup_slots});
    player
        .execute(MultiplayVerify2 {
            action: Action::SetSquads,
            args,
        })
        .await
}

pub(crate) async fn create_team(
    ctx: PostContext<'_>,
    request: request::Act2VMultiCreateTeamRequest,
) -> PlayerResponse {
    lobby(&ctx, &request.activity_id, LobbyRequest::Create).await
}

pub(crate) async fn join_team(
    ctx: PostContext<'_>,
    request: request::Act2VMultiJoinTeamRequest,
) -> PlayerResponse {
    lobby(&ctx, &request.activity_id, LobbyRequest::Join(request.team_id)).await
}

pub(crate) async fn start_match(
    ctx: PostContext<'_>,
    request: request::Act2VMultiStartMatchRequest,
) -> PlayerResponse {
    lobby(&ctx, &request.activity_id, LobbyRequest::Match(request.option)).await
}

pub(crate) async fn query_match(
    ctx: PostContext<'_>,
    request: request::Act2VMultiQueryMatchRequest,
) -> PlayerResponse {
    lobby(&ctx, &request.activity_id, LobbyRequest::Query(request.need_leave == Some(1))).await
}

pub(crate) async fn guide_battle_start(
    ctx: PostContext<'_>,
    request: request::Act2VMultiGuideBattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId":request.activity_id,"stageId":request.stage_id});
    player
        .execute(MultiplayVerify2 {
            action: Action::GuideBattleStart,
            args,
        })
        .await
}

pub(crate) async fn guide_battle_finish(
    ctx: PostContext<'_>,
    request: request::Act2VMultiGuideBattleFinishRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId":request.activity_id,"data":request.data,
        "battleData":request.battle_data,"giveUp":request.give_up.unwrap_or(false),
        "normal":request.normal,"football":request.football,"defence":request.defence});
    player
        .execute(MultiplayVerify2 {
            action: Action::GuideBattleFinish,
            args,
        })
        .await
}

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    request: request::Act2VMultiBattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let uid = ctx.uid.as_str();
    let args = ctx
        .state
        .multiplay_v3
        .start_battle(uid, &request.activity_id, &request.scene_id)
        .map_or_else(
            || json!({"activityId":request.activity_id,"sceneId":request.scene_id}),
            |battle| battle_args(&request.activity_id, &battle),
        );
    player
        .execute(MultiplayVerify2 {
            action: Action::BattleStart,
            args,
        })
        .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    request: request::Act2VMultiBattleFinishRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let uid = ctx.uid.as_str();
    let state = ctx.state.as_ref();
    let mut args = json!({"activityId":request.activity_id});
    if let Some(finish) = ctx
        .state
        .multiplay_v3
        .finish_battle(uid, &request.activity_id)
    {
        args = battle_args(&request.activity_id, &finish.battle);
        args["outcome"] = finish.outcome;
        args["isFriend"] = json!(
            state
                .social
                .read(|social| social.has_friend(uid, &finish.battle.partner_uid))
        );
    }
    player
        .execute(MultiplayVerify2 {
            action: Action::BattleFinish,
            args,
        })
        .await
}

pub(crate) async fn report(
    ctx: PostContext<'_>,
    request: request::Act2VMultiReportRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId":request.activity_id,"reasons":request.reasons});
    player
        .execute(MultiplayVerify2 {
            action: Action::Report,
            args,
        })
        .await
}

async fn lobby(ctx: &PostContext<'_>, activity: &str, request: LobbyRequest) -> PlayerResponse {
    let state = ctx.state.as_ref();
    let uid = ctx.uid.as_str();
    let now = ctx.clock.server_time_seconds();
    let action = match request {
        LobbyRequest::Create => Action::CreateTeam,
        LobbyRequest::Join(_) => Action::JoinTeam,
        LobbyRequest::Match(_) => Action::StartMatch,
        LobbyRequest::Query(_) => Action::QueryMatch,
    };
    let gateway = &state.multiplay_v3;
    let address = if matches!(action, Action::CreateTeam | Action::StartMatch) {
        let Some(address) = gateway.address(ctx.host) else {
            return service_unavailable();
        };
        address
    } else {
        String::new()
    };
    let out = send_to_shard(
        state,
        uid,
        now,
        MultiplayVerify2 { action, args: request.shard_args(activity) },
    )
    .await;
    let mut fields: Value = match super::decode_reply(out, None) {
        Ok(fields) => fields,
        Err(response) => return response,
    };
    let mut response = if let Some(result) = fields["result"].as_i64().filter(|result| *result != 0)
    {
        json!({"result":result,"team":null})
    } else if let LobbyRequest::Query(leave) = request {
        gateway.query(uid, activity, leave)
    } else {
        let Some(stages) = fields.get_mut("stages").and_then(|stages| {
            serde_json::from_value::<BTreeMap<String, Vec<String>>>(stages.take()).ok()
        }) else {
            return service_unavailable();
        };
        let profile = fields["profile"].take();
        match request {
            LobbyRequest::Join(team) => gateway.join(uid, activity, &team, profile, stages),
            LobbyRequest::Create => gateway.create(uid, activity, address, profile, stages),
            LobbyRequest::Match(option) => gateway.queue(uid, activity, address, profile, stages,
                &json!({"modeList":option["modeList"],"mentorType":option["beMentor"]})),
            LobbyRequest::Query(_) => unreachable!(),
        }
    };
    if action == Action::StartMatch {
        response
            .as_object_mut()
            .expect("促融共竞匹配响应")
            .remove("team");
    }
    if action != Action::QueryMatch {
        response["playerDataDelta"] = fields.get_mut("playerDataDelta").map(Value::take).unwrap_or_default();
    }
    json_value(response)
}

pub(crate) fn battle_args(activity: &str, battle: &BattleStart) -> Value {
    json!({"activityId":activity,"sceneId":battle.scene_id,"stageId":battle.stage_id,
        "modeId":battle.mode_id,"partnerUid":battle.partner_uid,"mentor":battle.mentor,
        "randomStage":battle.random_stage})
}
