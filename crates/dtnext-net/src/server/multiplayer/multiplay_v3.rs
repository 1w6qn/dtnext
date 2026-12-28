use super::lobby::{Lobby::V3, Request};
use dtnext_rules::multiplay_v3::Action;
use dtnext_shard::player_ops::multiplay::MultiplayV3;
use serde_json::{json, Value};

use crate::bindings::PlayerResponse;
use crate::server::{bad_request, send_to_shard, shard_reply, social, PostContext};

super::lobby::lobby_commands! {
    multiplay_v3 => V3(MultiplayV3);
    via update_and_deliver [get_info];
    handle battle_finish(ctx, req) => {
        let args = V3.finish_args(&ctx, &req.activity_id);
        update_and_deliver(&ctx, Action::BattleFinish, args).await
    };
    handle report(ctx, req) => {
        let player = ctx.player();
        let args = partner_args(&ctx, req.activity_id, Some(req.reasons.into()));
        player.execute(MultiplayV3 { action: Action::Report, args }).await
    };
    handle settle_like(ctx, req) => {
        let args = partner_args(&ctx, req.activity_id, None);
        update_and_deliver(&ctx, Action::SettleLike, args).await
    };
}

fn partner_args(ctx: &PostContext<'_>, activity: String, reasons: Option<Value>) -> Value {
    let scene_id = ctx
        .state
        .multiplay_v3
        .finish_battle(&ctx.uid, &activity)
        .map(|finish| finish.battle.scene_id);
    let mut args = json!({"activityId": activity, "sceneId": scene_id});
    if let Some(reasons) = reasons {
        args["reasons"] = reasons;
    }
    args
}

async fn update_and_deliver(
    ctx: &PostContext<'_>,
    action: Action,
    args: Value,
) -> PlayerResponse {
    let out = ctx.player().dispatch(MultiplayV3 { action, args }).await;
    if matches!(out, Some(Ok(_)))
        && social::social_drain(ctx.state, &ctx.uid, ctx.now)
            .await
            .is_err()
    {
        tracing::warn!(uid = %ctx.uid, "multiplay V3 social delivery deferred");
    }
    shard_reply(out, 200)
}

async fn invite_command(ctx: &PostContext<'_>, action: Action, args: Value) -> PlayerResponse {
    shard_reply(ctx.player().dispatch(MultiplayV3 { action, args }).await, 200)
}

pub(super) async fn refresh_invites(ctx: &PostContext<'_>, activity: &str) -> PlayerResponse {
    invite_command(ctx, Action::InviteRefresh, json!({"activityId": activity})).await
}

pub(super) async fn send_invite(
    ctx: &PostContext<'_>,
    activity: &str,
    target: &str,
) -> Result<i64, PlayerResponse> {
    let state = ctx.state;
    let uid = ctx.uid.as_str();
    if !state.social.read(|social| social.has_friend(uid, target)) {
        return Ok(3);
    }
    let Some(team_id) = state.multiplay_v3.room_for_invite(uid, activity) else {
        return Ok(3);
    };
    if state.multiplay_v3.room_presence(target, activity).is_some() {
        return Ok(2);
    }
    let args = json!({"activityId": activity, "fromUid": uid, "teamId": team_id});
    #[derive(serde::Deserialize)]
    struct InviteReply {
        result: i64,
    }
    let command = MultiplayV3 { action: Action::InviteReceive, args };
    let out = send_to_shard(state, target, ctx.now, command).await;
    let reply: InviteReply = super::decode_reply(out, Some("invalid invite reply"))?;
    Ok(reply.result)
}

pub(super) async fn process_invite(
    ctx: &PostContext<'_>,
    activity: &str,
    from_uid: &str,
    index: i64,
    operate: i64,
) -> PlayerResponse {
    let state = ctx.state;
    let uid = ctx.uid.as_str();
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
    invite_command(ctx, Action::InviteProcess, args).await
}

pub(super) async fn switch_invite_accept(
    ctx: &PostContext<'_>,
    activity: &str,
    operate: Option<i64>,
) -> PlayerResponse {
    let Some(operate) = operate else {
        return bad_request();
    };
    let args = json!({"activityId": activity, "operate": operate});
    invite_command(ctx, Action::InviteSwitch, args).await
}
