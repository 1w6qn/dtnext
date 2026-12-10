use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_rules::enemy_duel::Mode;
use dtnext_shard::{ShardRequest, ShardResult};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::server::{bad_request, json_ok, send_to_shard, service_unavailable, shard_reply};
use crate::{enemy_duel, ServerState};

type HttpResponse = Response<Full<Bytes>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Admission {
    mode: Mode,
    player_brief: Value,
}

async fn command(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: &str,
    args: Value,
) -> Option<ShardResult> {
    send_to_shard(state, uid, |reply| ShardRequest::EnemyDuelCommand {
        uid: uid.to_owned(),
        now,
        action: action.to_owned(),
        args,
        reply,
    })
    .await
}

fn reply(body: Value) -> HttpResponse {
    json_ok(body.to_string().into_bytes())
}

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    host: &str,
) -> Result<HttpResponse, Infallible> {
    macro_rules! parse {
        ($name:ident) => {
            match request::$name::parse(body) {
                Ok(request) => request,
                Err(_) => return Ok(bad_request()),
            }
        };
    }
    let now = clock.server_time_seconds();
    macro_rules! admission {
        ($activity:expr, $mode:expr) => {
            match command(state, uid, now, "mode", json!({
                "activityId":$activity,"modeId":$mode
            })).await {
                Some(Ok(reply)) => match dtnext_json::from_slice::<Admission>(&reply.bytes) {
                    Ok(admission) => admission,
                    Err(error) => {
                        tracing::error!(%error, "Invalid EnemyDuel admission reply");
                        return Ok(service_unavailable());
                    }
                },
                result => return Ok(shard_reply(result, 200)),
            }
        };
    }
    let gateway = state.enemy_duel();
    let (action, args) = match handler {
        Handler::EnemyDuelSingleBattleStart => {
            let r = parse!(EnemyDuelSingleBattleStartRequest);
            (
                "singleBattleStart",
                json!({"activityId":r.activity_id,"modeId":r.mode_id}),
            )
        }
        Handler::EnemyDuelSingleBattleFinish => {
            let r = parse!(EnemyDuelSingleBattleFinishRequest);
            (
                "singleBattleFinish",
                json!({
                    "activityId":r.activity_id, "data":r.data,"battleData":r.battle_data,
                    "settle":r.settle,"surviveUnits":r.survive_units,"bornUnits":r.born_units
                }),
            )
        }
        Handler::EnemyDuelCreateTeam => {
            let r = parse!(EnemyDuelCreateTeamRequest);
            let Some(address) = gateway.address(host) else {
                return Ok(service_unavailable());
            };
            let admission = admission!(r.activity_id, r.mode_id);
            if !admission.mode.is_multi_player || !admission.mode.is_room {
                return Ok(bad_request());
            }
            return Ok(reply(gateway.create(
                uid,
                admission.player_brief,
                admission.mode,
                address,
            )));
        }
        Handler::EnemyDuelStartMatch => {
            let r = parse!(EnemyDuelStartMatchRequest);
            let Some(address) = gateway.address(host) else {
                return Ok(service_unavailable());
            };
            let admission = admission!(r.activity_id, r.mode_id);
            if !admission.mode.is_multi_player || admission.mode.is_room {
                return Ok(bad_request());
            }
            return Ok(reply(gateway.queue(
                uid,
                admission.player_brief,
                admission.mode,
                address,
            )));
        }
        Handler::EnemyDuelQueryMatch => {
            let r = parse!(EnemyDuelQueryMatchRequest);
            return Ok(reply(gateway.query(
                uid,
                &r.activity_id,
                r.need_leave.unwrap_or(false),
            )));
        }
        Handler::EnemyDuelJoinTeam => {
            let r = parse!(EnemyDuelJoinTeamRequest);
            let code = r
                .team_id
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']');
            let Some(mode) = gateway.room_mode(code, &r.activity_id) else {
                return Ok(reply(enemy_duel::reply(json!({"result":3,"team":null}))));
            };
            let admission = admission!(r.activity_id, mode);
            return Ok(reply(gateway.join(
                uid,
                admission.player_brief,
                admission.mode,
                code,
            )));
        }
        Handler::EnemyDuelMultiBattleStart => {
            let r = parse!(EnemyDuelMultiBattleStartRequest);
            let Some(mode) = gateway.scene_mode(&r.scene_id, &r.activity_id, uid) else {
                return Ok(bad_request());
            };
            (
                "multiBattleStart",
                json!({
                    "activityId":r.activity_id, "sceneId":r.scene_id,"modeId":mode.mode_id,"stageId":mode.stage_id
                }),
            )
        }
        Handler::EnemyDuelMultiBattleFinish => {
            let r = parse!(EnemyDuelMultiBattleFinishRequest);
            if let Some(outcome) = gateway
                .outcome(&r.scene_id, uid)
                .filter(|outcome| outcome["activityId"].as_str() == Some(&r.activity_id))
            {
                match enemy_duel::record_outcome(state, now, uid, outcome).await {
                    Some(Ok(_)) => {}
                    result => return Ok(shard_reply(result, 200)),
                }
            }
            (
                "multiBattleFinish",
                json!({
                    "activityId":r.activity_id, "sceneId":r.scene_id,"data":r.data,"battleData":r.battle_data,
                    "surviveUnits":r.survive_units,"bornUnits":r.born_units
                }),
            )
        }
        _ => return Ok(bad_request()),
    };
    Ok(shard_reply(
        command(state, uid, now, action, args).await,
        200,
    ))
}
