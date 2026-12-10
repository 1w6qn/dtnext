use std::{collections::BTreeMap, convert::Infallible};

use bytes::Bytes;
use dtnext_contract::{Handler, request};
use dtnext_clock::Clock;
use dtnext_rules::multiplay_verify2::Action;
use dtnext_shard::ShardRequest;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::server::{bad_request, json_ok, send_to_shard, service_unavailable, shard_reply};
use crate::{multiplay_v3::BattleStart, state::ServerState};

type HttpResponse = Response<Full<Bytes>>;

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    host: &str,
) -> Result<HttpResponse, Infallible> {
    macro_rules! parse {
        ($name:ident) => {{
            let Ok(request) = request::$name::parse(body) else {
                return Ok(bad_request());
            };
            request
        }};
    }
    let gateway = state.multiplay_v3();
    let now = clock.server_time_seconds();
    let (action, args) = match handler {
        Handler::MultiplayVerify2GetInfo => {
            let request = parse!(Act2VMultiQueryGetInfoRequest);
            (Action::GetInfo, json!({"activityId":request.activity_id}))
        }
        Handler::MultiplayVerify2SetSquads => {
            let request = parse!(Act2VMultiSetSquadsRequest);
            (
                Action::SetSquads,
                json!({"activityId":request.activity_id,"preferSlots":request.prefer_slots,"backupSlots":request.backup_slots}),
            )
        }
        Handler::MultiplayVerify2CreateTeam => {
            let request = parse!(Act2VMultiCreateTeamRequest);
            (
                Action::CreateTeam,
                json!({"activityId":request.activity_id}),
            )
        }
        Handler::MultiplayVerify2JoinTeam => {
            let request = parse!(Act2VMultiJoinTeamRequest);
            (
                Action::JoinTeam,
                json!({"activityId":request.activity_id,"teamId":request.team_id}),
            )
        }
        Handler::MultiplayVerify2StartMatch => {
            let request = parse!(Act2VMultiStartMatchRequest);
            (
                Action::StartMatch,
                json!({"activityId":request.activity_id,"option":request.option}),
            )
        }
        Handler::MultiplayVerify2QueryMatch => {
            let request = parse!(Act2VMultiQueryMatchRequest);
            let leave = request.need_leave.unwrap_or(0);
            if !matches!(leave, 0 | 1) {
                return Ok(bad_request());
            }
            (
                Action::QueryMatch,
                json!({"activityId":request.activity_id,"needLeave":leave}),
            )
        }
        Handler::MultiplayVerify2GuideBattleStart => {
            let request = parse!(Act2VMultiGuideBattleStartRequest);
            (
                Action::GuideBattleStart,
                json!({"activityId":request.activity_id,"stageId":request.stage_id}),
            )
        }
        Handler::MultiplayVerify2GuideBattleFinish => {
            let request = parse!(Act2VMultiGuideBattleFinishRequest);
            (
                Action::GuideBattleFinish,
                json!({"activityId":request.activity_id,"data":request.data,
                "battleData":request.battle_data,"giveUp":request.give_up.unwrap_or(false),
                "normal":request.normal,"football":request.football,"defence":request.defence}),
            )
        }
        Handler::MultiplayVerify2BattleStart => {
            let request = parse!(Act2VMultiBattleStartRequest);
            let args = gateway
                .start_battle(uid, &request.activity_id, &request.scene_id)
                .map_or_else(
                    || json!({"activityId":request.activity_id,"sceneId":request.scene_id}),
                    |battle| battle_args(&request.activity_id, &battle),
                );
            (Action::BattleStart, args)
        }
        Handler::MultiplayVerify2BattleFinish => {
            let request = parse!(Act2VMultiBattleFinishRequest);
            let mut args = json!({"activityId":request.activity_id});
            if let Some(finish) = gateway.finish_battle(uid, &request.activity_id) {
                args = battle_args(&request.activity_id, &finish.battle);
                args["outcome"] = finish.outcome;
                args["isFriend"] = json!(
                    state
                        .social()
                        .read(|social| social.has_friend(uid, &finish.battle.partner_uid))
                );
            }
            (Action::BattleFinish, args)
        }
        Handler::MultiplayVerify2Report => {
            let request = parse!(Act2VMultiReportRequest);
            (
                Action::Report,
                json!({"activityId":request.activity_id,"reasons":request.reasons}),
            )
        }
        _ => return Ok(bad_request()),
    };
    let address = if matches!(action, Action::CreateTeam | Action::StartMatch) {
        let Some(address) = gateway.address(host) else {
            return Ok(service_unavailable());
        };
        address
    } else {
        String::new()
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::MultiplayVerify2 {
        uid: uid.to_owned(),
        now,
        action,
        args: args.clone(),
        reply,
    })
    .await;
    if !matches!(
        action,
        Action::CreateTeam | Action::JoinTeam | Action::StartMatch | Action::QueryMatch
    ) {
        return Ok(shard_reply(out, 200));
    }
    let Some(Ok(answer)) = out else {
        return Ok(shard_reply(out, 200));
    };
    let Ok(fields) = dtnext_json::from_slice::<Value>(&answer.bytes) else {
        return Ok(service_unavailable());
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
            return Ok(service_unavailable());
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
    Ok(json_ok(response.to_string().into_bytes()))
}

pub(crate) fn battle_args(activity: &str, battle: &BattleStart) -> Value {
    json!({"activityId":activity,"sceneId":battle.scene_id,"stageId":battle.stage_id,
        "modeId":battle.mode_id,"partnerUid":battle.partner_uid,"mentor":battle.mentor,
        "randomStage":battle.random_stage})
}
