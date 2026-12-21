use dtnext_contract::request;
use dtnext_rules::enemy_duel::Mode;
use dtnext_shard::player_ops::enemy_duel::EnemyDuelCommand;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, json_value, send_to_shard, service_unavailable, shard_reply};
use crate::enemy_duel;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Admission {
    mode: Mode,
    player_brief: Value,
}

crate::bindings::player_commands! {
    single_battle_start(r: request::EnemyDuelSingleBattleStartRequest) => EnemyDuelCommand {
        action: "singleBattleStart".to_owned(),
        args: json!({"activityId": r.activity_id, "modeId": r.mode_id}),
    };
    single_battle_finish(r: request::EnemyDuelSingleBattleFinishRequest) => EnemyDuelCommand {
        action: "singleBattleFinish".to_owned(),
        args: json!({
            "activityId": r.activity_id, "data": r.data, "battleData": r.battle_data,
            "settle": r.settle, "surviveUnits": r.survive_units, "bornUnits": r.born_units
        }),
    };
}

pub(crate) async fn create_team(
    ctx: PostContext<'_>,
    r: request::EnemyDuelCreateTeamRequest,
) -> PlayerResponse {
    enter(ctx, &r.activity_id, &r.mode_id, Entry::Room).await
}

pub(crate) async fn start_match(
    ctx: PostContext<'_>,
    r: request::EnemyDuelStartMatchRequest,
) -> PlayerResponse {
    enter(ctx, &r.activity_id, &r.mode_id, Entry::Queue).await
}

enum Entry {
    Room,
    Queue,
}

async fn enter(ctx: PostContext<'_>, activity: &str, mode_id: &str, entry: Entry) -> PlayerResponse {
    let duel = &ctx.state.enemy_duel;
    let Some(address) = duel.address(ctx.host) else {
        return service_unavailable();
    };
    let Admission { mode, player_brief } = match admission(&ctx, activity, mode_id).await {
        Ok(admission) => admission,
        Err(response) => return response,
    };
    if !mode.is_multi_player {
        return bad_request();
    }
    match (entry, mode.is_room) {
        (Entry::Room, true) => json_value(duel.create(&ctx.uid, player_brief, mode, address)),
        (Entry::Queue, false) => json_value(duel.queue(&ctx.uid, player_brief, mode, address)),
        _ => bad_request(),
    }
}

pub(crate) async fn query_match(
    ctx: PostContext<'_>,
    r: request::EnemyDuelQueryMatchRequest,
) -> PlayerResponse {
    json_value(ctx.state.enemy_duel.query(
        ctx.uid.as_str(),
        &r.activity_id,
        r.need_leave.unwrap_or(false),
    ))
}

pub(crate) async fn join_team(
    ctx: PostContext<'_>,
    r: request::EnemyDuelJoinTeamRequest,
) -> PlayerResponse {
    let code = r
        .team_id
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let Some(mode) = ctx.state.enemy_duel.room_mode(code, &r.activity_id) else {
        return json_value(enemy_duel::reply(json!({"result":3,"team":null})));
    };
    let admission = match admission(&ctx, &r.activity_id, &mode).await {
        Ok(admission) => admission,
        Err(response) => return response,
    };
    json_value(ctx.state.enemy_duel.join(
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
    let Some(mode) = ctx
        .state
        .enemy_duel
        .scene_mode(&r.scene_id, &r.activity_id, player.uid)
    else {
        return bad_request();
    };
    let args = json!({
        "activityId":r.activity_id, "sceneId":r.scene_id,"modeId":mode.mode_id,
        "stageId":mode.stage_id, "sceneStageAt":mode.stage_selected_at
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
    if let Some(outcome) = ctx
        .state
        .enemy_duel
        .outcome(&r.scene_id, player.uid)
        .filter(|outcome| outcome["activityId"].as_str() == Some(&r.activity_id))
    {
        match enemy_duel::record_outcome(&ctx.state, player.now, player.uid, outcome).await {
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
    activity: &str,
    mode: &str,
) -> Result<Admission, PlayerResponse> {
    let now = ctx.clock.server_time_seconds();
    let args = json!({"activityId": activity, "modeId": mode});
    let result = send_to_shard(&ctx.state, &ctx.uid, now, EnemyDuelCommand {
        action: "mode".to_owned(),
        args,
    }).await;
    super::decode_reply(result, Some("Invalid EnemyDuel admission reply"))
}
