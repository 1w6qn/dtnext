use dtnext_contract::request;
use dtnext_rules::enemy_duel::Mode;
use dtnext_shard::player_ops::enemy_duel::EnemyDuelCommand;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::server::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, json_value, service_unavailable, shard_reply};
use crate::gateway::enemy_duel;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Admission {
    mode: Mode,
    player_brief: Value,
}

crate::server::bindings::json_commands! {
    enemy_duel => operation EnemyDuelCommand(owned_path);
    manual [join_team, multi_battle_start, multi_battle_finish];
    handle create_team(ctx, req) => enter(ctx, &req.activity_id, &req.mode_id, Entry::Room).await;
    handle start_match(ctx, req) => enter(ctx, &req.activity_id, &req.mode_id, Entry::Queue).await;
    handle query_match(ctx, req) =>
        json_value(ctx.state.enemy_duel.query(&ctx.uid, &req.activity_id, req.need_leave.unwrap_or(false)));
}

enum Entry {
    Room,
    Queue,
}

async fn enter(ctx: PostContext<'_>, activity: &str, mode_id: &str, entry: Entry) -> PlayerResponse {
    let duel = &ctx.state.enemy_duel;
    let Some(address) = duel.endpoint.address(ctx.host()) else {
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
        match enemy_duel::record_outcome(ctx.state, player.now, player.uid, outcome).await {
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
    let args = json!({"activityId": activity, "modeId": mode});
    let command = EnemyDuelCommand { action: "mode".to_owned(), args };
    let result = ctx.player().dispatch(command).await;
    super::decode_reply(result, Some("Invalid EnemyDuel admission reply"))
}
