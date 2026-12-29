pub(super) mod operators;
pub(super) mod profile;
pub(super) mod sdk;

use super::*;
use crate::server::bindings::PlayerResponse;
use dtnext_contract::{request, time_response::ServerTimeRoute, BodyError};
use dtnext_shard::player_ops::sync::{AccountSync, StatusModules};

pub(crate) async fn server_time(ctx: GetContext<'_>) -> PlayerResponse {
    json_ok(ServerTimeRoute::Game.body(ctx.now))
}

pub(crate) async fn server_time_auth(ctx: GetContext<'_>) -> PlayerResponse {
    json_ok(ServerTimeRoute::Auth.body(ctx.now))
}

pub(crate) async fn login(
    ctx: PostContext<'_>,
    req: Result<request::LoginRequest, BodyError>,
) -> PlayerResponse {
    let request = req.unwrap_or_default();
    json_ok(ctx.state.login_with_build(
        request.token.as_deref().unwrap_or_default(),
        request.client_version.as_deref(),
        request.assets_version.as_deref(),
    ))
}

pub(crate) async fn captcha_register(ctx: PostContext<'_>, req: request::UserGuestCaptchaRequest) -> PlayerResponse {
    if let Some(accounts) = ctx.state.accounts.as_ref().filter(|_| ctx.state.auth_mode == crate::AuthMode::Managed) {
        return match accounts.guest_captcha(req).await {
            Ok(response) => json_value(response),
            Err(_) => service_unavailable(),
        };
    }
    json_status(
        StatusCode::SERVICE_UNAVAILABLE,
        dtnext_contract::errors::body_with_msg(
            dtnext_contract::errors::SHARD_ERROR,
            "本机服务未配置游客注册人机验证",
        ),
    )
}

async fn sync(ctx: PostContext<'_>, op: AccountSync) -> PlayerResponse {
    let player = ctx.player();
    match ctx.state.social.try_sync(player.uid, player.now, op.clone()).await {
        Ok(Some(result)) => return shard_reply(Some(result), player.status),
        Err(_) => return service_unavailable(),
        Ok(None) => {}
    }
    social::social_reconcile(ctx.state, &ctx.uid, player.now).await;
    player.execute(op).await
}

pub(crate) async fn sync_data(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    let accept_gzip = ctx.accepts_gzip();
    let phase_now = ctx.clock.phase_time_seconds();
    sync(
        ctx,
        AccountSync::Data {
            accept_gzip,
            phase_now,
        },
    )
    .await
}
pub(crate) async fn sync_status(ctx: PostContext<'_>, req: request::PlayerSyncStatusRequest) -> PlayerResponse {
    sync(ctx, AccountSync::Status(StatusModules::new(req.modules, req.params))).await
}
pub(crate) async fn sync_push_message(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    sync(ctx, AccountSync::Push).await
}
pub(crate) async fn online_ping(_ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    json_ok(r#"{"alertTime":600,"interval":120,"message":"OK","result":0,"timeLeft":-1}"#)
}

pub(crate) async fn online_loginout(
    ctx: PostContext<'_>,
    req: Result<request::OnlineLoginoutRequest, BodyError>,
) -> PlayerResponse {
    if ctx.state.auth_mode == crate::AuthMode::Managed {
        let Ok(req) = req else {
            return bad_request();
        };
        // HGSDK uses type 1 on login and type 0 on logout.
        let logout = match req.transition {
            0 => true,
            1 => false,
            _ => return bad_request(),
        };
        let Some(accounts) = &ctx.state.accounts else {
            return service_unavailable();
        };
        let secret = ctx.headers.get("secret").and_then(|v| v.to_str().ok());
        if !secret.is_some_and(|secret| {
            accounts.notify_game_session(&ctx.uid, secret, &req.token, logout)
        }) {
            return unauthorized();
        }
    }
    json_ok(r#"{"result":0}"#)
}

pub(crate) async fn admin_cheat(
    _ctx: PostContext<'_>,
    _: request::CheatRequest,
) -> PlayerResponse {
    json_ok(r#"{"status":0,"result":0}"#)
}
pub(crate) async fn admin_get_version(_ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    json_ok(concat!(
        r#"{"status":0,"result":0,"version":""#,
        env!("CARGO_PKG_VERSION"),
        r#""}"#
    ))
}
