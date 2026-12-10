use bytes::Bytes;
use dtnext_contract::request;
use dtnext_rules::enemy_duel::Mode;
use dtnext_shard::ShardResult;
use dtnext_shard::player_ops::enemy_duel::EnemyDuelCommand;
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, json_ok, send_to_shard, service_unavailable, shard_reply};
use crate::{ServerState, enemy_duel};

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
    send_to_shard(state, uid, now, EnemyDuelCommand {
        action: action.to_owned(),
        args,
    })
    .await
}

fn reply(body: Value) -> HttpResponse {
    json_ok(body.to_string().into_bytes())
}

pub(crate) async fn single_battle_start(
    ctx: PostContext<'_>,
    r: request::EnemyDuelSingleBattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"activityId":r.activity_id,"modeId":r.mode_id});
    player
        .execute(EnemyDuelCommand {
            action: "singleBattleStart".to_owned(),
            args,
        })
        .await
}

pub(crate) async fn single_battle_finish(
    ctx: PostContext<'_>,
    r: request::EnemyDuelSingleBattleFinishRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({
        "activityId":r.activity_id, "data":r.data,"battleData":r.battle_data,
        "settle":r.settle,"surviveUnits":r.survive_units,"bornUnits":r.born_units
    });
    player
        .execute(EnemyDuelCommand {
            action: "singleBattleFinish".to_owned(),
            args,
        })
        .await
}

pub(crate) async fn create_team(
    ctx: PostContext<'_>,
    r: request::EnemyDuelCreateTeamRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let Some(address) = ctx.state.enemy_duel().address(ctx.host) else {
        return service_unavailable();
    };
    let admission = match admission(&ctx, now, &r.activity_id, &r.mode_id).await {
        Ok(admission) => admission,
        Err(response) => return response,
    };
    if !admission.mode.is_multi_player || !admission.mode.is_room {
        return bad_request();
    }
    reply(ctx.state.enemy_duel().create(
        ctx.uid.as_str(),
        admission.player_brief,
        admission.mode,
        address,
    ))
}

pub(crate) async fn start_match(
    ctx: PostContext<'_>,
    r: request::EnemyDuelStartMatchRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let Some(address) = ctx.state.enemy_duel().address(ctx.host) else {
        return service_unavailable();
    };
    let admission = match admission(&ctx, now, &r.activity_id, &r.mode_id).await {
        Ok(admission) => admission,
        Err(response) => return response,
    };
    if !admission.mode.is_multi_player || admission.mode.is_room {
        return bad_request();
    }
    reply(ctx.state.enemy_duel().queue(
        ctx.uid.as_str(),
        admission.player_brief,
        admission.mode,
        address,
    ))
}

pub(crate) async fn query_match(
    ctx: PostContext<'_>,
    r: request::EnemyDuelQueryMatchRequest,
) -> PlayerResponse {
    reply(ctx.state.enemy_duel().query(
        ctx.uid.as_str(),
        &r.activity_id,
        r.need_leave.unwrap_or(false),
    ))
}

pub(crate) async fn join_team(
    ctx: PostContext<'_>,
    r: request::EnemyDuelJoinTeamRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let code = r
        .team_id
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let Some(mode) = ctx.state.enemy_duel().room_mode(code, &r.activity_id) else {
        return reply(enemy_duel::reply(json!({"result":3,"team":null})));
    };
    let admission = match admission(&ctx, now, &r.activity_id, &mode).await {
        Ok(admission) => admission,
        Err(response) => return response,
    };
    reply(ctx.state.enemy_duel().join(
        ctx.uid.as_str(),
        admission.player_brief,
        admission.mode,
        code,
    ))
}

pub(crate) async fn multi_battle_start(
    ctx: PostContext<'_>,
    r: request::EnemyDuelMultiBattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let uid = ctx.uid.as_str();
    let Some(mode) = ctx
        .state
        .enemy_duel()
        .scene_mode(&r.scene_id, &r.activity_id, uid)
    else {
        return bad_request();
    };
    let args = json!({
        "activityId":r.activity_id, "sceneId":r.scene_id,"modeId":mode.mode_id,"stageId":mode.stage_id
    });
    player
        .execute(EnemyDuelCommand {
            action: "multiBattleStart".to_owned(),
            args,
        })
        .await
}

pub(crate) async fn multi_battle_finish(
    ctx: PostContext<'_>,
    r: request::EnemyDuelMultiBattleFinishRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let now = player.now;
    let uid = ctx.uid.as_str();
    let state = ctx.state.as_ref();
    if let Some(outcome) = ctx
        .state
        .enemy_duel()
        .outcome(&r.scene_id, uid)
        .filter(|outcome| outcome["activityId"].as_str() == Some(&r.activity_id))
    {
        match enemy_duel::record_outcome(state, now, uid, outcome).await {
            Some(Ok(_)) => {}
            result => return shard_reply(result, 200),
        }
    }
    let args = json!({
        "activityId":r.activity_id, "sceneId":r.scene_id,"data":r.data,"battleData":r.battle_data,
        "surviveUnits":r.survive_units,"bornUnits":r.born_units
    });
    player
        .execute(EnemyDuelCommand {
            action: "multiBattleFinish".to_owned(),
            args,
        })
        .await
}

async fn admission(
    ctx: &PostContext<'_>,
    now: i64,
    activity: &str,
    mode: &str,
) -> Result<Admission, PlayerResponse> {
    let args = json!({"activityId": activity, "modeId": mode});
    match command(&ctx.state, &ctx.uid, now, "mode", args).await {
        Some(Ok(reply)) => dtnext_json::from_slice(&reply.bytes).map_err(|error| {
            tracing::error!(%error, "Invalid EnemyDuel admission reply");
            service_unavailable()
        }),
        result => Err(shard_reply(result, 200)),
    }
}
