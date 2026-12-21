use super::lobby::{Lobby::V3, Request};
use dtnext_contract::request;
use dtnext_rules::multiplay_v3::Action;
use dtnext_shard::ShardResult;
use dtnext_shard::player_ops::multiplay::MultiplayV3;
use serde_json::{Value, json};

use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use crate::server::{
    bad_request, json_ok, send_to_shard, shard_reply, social,
};
use crate::state::ServerState;

super::lobby::lobby_commands! {
    multiplay_v3 => V3(MultiplayV3);
    via update_and_deliver [get_info];
    handle battle_finish(ctx, req) => {
        let now = ctx.clock.server_time_seconds();
        let args = V3.finish_args(&ctx, &req.activity_id);
        update_and_deliver(&ctx, now, Action::BattleFinish, args).await
    };
    handle report(ctx, req) => {
        let player = ctx.player();
        let args = partner_args(&ctx, req.activity_id, Some(req.reasons.into()));
        player.execute(MultiplayV3 { action: Action::Report, args }).await
    };
    handle settle_like(ctx, req) => {
        let now = ctx.clock.server_time_seconds();
        let args = partner_args(&ctx, req.activity_id, None);
        update_and_deliver(&ctx, now, Action::SettleLike, args).await
    };
}

fn partner_args(ctx: &PostContext<'_>, activity: String, reasons: Option<Value>) -> Value {
    let scene_id = ctx.state.multiplay_v3.finish_battle(&ctx.uid, &activity)
        .map(|finish| finish.battle.scene_id);
    let mut args = json!({"activityId": activity, "sceneId": scene_id});
    if let Some(reasons) = reasons {
        args["reasons"] = reasons;
    }
    args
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

pub(super) async fn refresh_invites(
    state: &ServerState,
    uid: &str,
    activity: &str,
    now: i64,
) -> PlayerResponse {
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
) -> PlayerResponse {
    let result = |code| {
        json_ok(dtnext_contract::response::invite_send_body(
            code,
            dtnext_contract::encode::EMPTY_DELTA,
        ))
    };
    let Some(target) = target.filter(|target| !target.is_empty() && *target != uid) else {
        return bad_request();
    };
    if !state.social.read(|social| social.has_friend(uid, target)) {
        return result(3);
    }
    let Some(team_id) = state.multiplay_v3.room_for_invite(uid, activity) else {
        return result(3);
    };
    if state.multiplay_v3.room_presence(target, activity).is_some() {
        return result(2);
    }
    let args = json!({"activityId": activity, "fromUid": uid, "teamId": team_id});
    #[derive(serde::Deserialize)]
    struct InviteReply {
        result: i64,
    }
    let out = command(state, target, now, Action::InviteReceive, args).await;
    match super::decode_reply::<InviteReply>(out, Some("invalid invite reply")) {
        Ok(reply) => result(reply.result),
        Err(response) => response,
    }
}

pub(super) async fn process_invite(
    state: &ServerState,
    uid: &str,
    activity: &str,
    request: &request::ProcessInviteRequest,
    now: i64,
) -> PlayerResponse {
    let (Some(from_uid), Some(index), Some(operate)) =
        (&request.from_uid, request.from_idx, request.operate)
    else {
        return bad_request();
    };
    let team_id = if operate == 1
        && state.social.read(|social| social.has_friend(uid, from_uid))
        && state.multiplay_v3.room_presence(uid, activity).is_none()
    {
        state.multiplay_v3.room_for_invite(from_uid, activity)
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
) -> PlayerResponse {
    let Some(operate) = operate else {
        return bad_request();
    };
    let args = json!({"activityId": activity, "operate": operate});
    shard_reply(
        command(state, uid, now, Action::InviteSwitch, args).await,
        200,
    )
}
