use std::collections::BTreeMap;

use dtnext_contract::request;
use dtnext_rules::multiplay_verify2::Action;
use dtnext_shard::player_ops::multiplay::MultiplayVerify2;
use serde_json::{Value, json};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, json_ok, send_to_shard, service_unavailable, shard_reply};
use crate::multiplay_v3::BattleStart;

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
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId":request.activity_id});
    lobby(&ctx, now, Action::CreateTeam, args).await
}

pub(crate) async fn join_team(
    ctx: PostContext<'_>,
    request: request::Act2VMultiJoinTeamRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId":request.activity_id,"teamId":request.team_id});
    lobby(&ctx, now, Action::JoinTeam, args).await
}

pub(crate) async fn start_match(
    ctx: PostContext<'_>,
    request: request::Act2VMultiStartMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId":request.activity_id,"option":request.option});
    lobby(&ctx, now, Action::StartMatch, args).await
}

pub(crate) async fn query_match(
    ctx: PostContext<'_>,
    request: request::Act2VMultiQueryMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let leave = request.need_leave.unwrap_or(0);
    if !matches!(leave, 0 | 1) {
        return bad_request();
    }
    let args = json!({"activityId":request.activity_id,"needLeave":leave});
    lobby(&ctx, now, Action::QueryMatch, args).await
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
        .multiplay_v3()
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
        .multiplay_v3()
        .finish_battle(uid, &request.activity_id)
    {
        args = battle_args(&request.activity_id, &finish.battle);
        args["outcome"] = finish.outcome;
        args["isFriend"] = json!(
            state
                .social()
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

async fn lobby(ctx: &PostContext<'_>, now: i64, action: Action, args: Value) -> PlayerResponse {
    let state = ctx.state.as_ref();
    let uid = ctx.uid.as_str();
    let gateway = state.multiplay_v3();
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
        MultiplayVerify2 {
            action,
            args: args.clone(),
        },
    )
    .await;
    let Some(Ok(answer)) = out else {
        return shard_reply(out, 200);
    };
    let Ok(fields) = dtnext_json::from_slice::<Value>(&answer.bytes) else {
        return service_unavailable();
    };
    let activity = args["activityId"].as_str().unwrap_or_default();
    let mut response = if let Some(result) = fields["result"].as_i64().filter(|result| *result != 0)
    {
        json!({"result":result,"team":null})
    } else if action == Action::QueryMatch {
        gateway.query(uid, activity, args["needLeave"] == 1)
    } else {
        let Ok(stages) =
            serde_json::from_value::<BTreeMap<String, Vec<String>>>(fields["stages"].clone())
        else {
            return service_unavailable();
        };
        let profile = fields["profile"].clone();
        match action {
            Action::CreateTeam => gateway.create(uid, activity, address, profile, stages),
            Action::JoinTeam => gateway.join(uid, activity, args["teamId"].as_str().unwrap_or_default(), profile, stages),
            Action::StartMatch => gateway.queue(uid, activity, address, profile, stages,
                &json!({"modeList":args["option"]["modeList"],"mentorType":args["option"]["beMentor"]})),
            _ => unreachable!(),
        }
    };
    if action == Action::StartMatch {
        response
            .as_object_mut()
            .expect("促融共竞匹配响应")
            .remove("team");
    }
    if action != Action::QueryMatch {
        response["playerDataDelta"] = fields["playerDataDelta"].clone();
    }
    json_ok(response.to_string().into_bytes())
}

pub(crate) fn battle_args(activity: &str, battle: &BattleStart) -> Value {
    json!({"activityId":activity,"sceneId":battle.scene_id,"stageId":battle.stage_id,
        "modeId":battle.mode_id,"partnerUid":battle.partner_uid,"mentor":battle.mentor,
        "randomStage":battle.random_stage})
}
