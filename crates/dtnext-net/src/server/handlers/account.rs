use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::{BodyError, request, time_response};
use dtnext_shard::player_ops::sync::AccountSync;

pub(crate) async fn server_time(ctx: GetContext<'_>) -> PlayerResponse {
    json_ok(time_response::server_time_body(ctx.now))
}

pub(crate) async fn server_time_auth(ctx: GetContext<'_>) -> PlayerResponse {
    json_ok(time_response::server_time_body_auth(ctx.now))
}

pub(crate) async fn login(
    ctx: PostContext<'_>,
    req: Result<request::LoginRequest, BodyError>,
) -> PlayerResponse {
    let request = req.unwrap_or_default();
    json_ok(ctx.state.login_with_build(
        request.token.as_deref().unwrap_or_default(),
        request.client_version.as_deref(), request.assets_version.as_deref(),
    ))
}

pub(crate) async fn captcha_register(_ctx: PostContext<'_>, _: ()) -> PlayerResponse {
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
    match ctx.state.social().try_sync(player.uid, player.now, op).await {
        Ok(Some(result)) => return shard_reply(Some(result), player.status),
        Err(_) => return shard_reply(None, player.status),
        Ok(None) => {}
    }
    social::social_reconcile(&ctx.state, &ctx.uid, player.now).await;
    player.execute(op).await
}

pub(crate) async fn sync_data(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    let accept_gzip = ctx.accept_gzip;
    let phase_now = ctx.clock.for_realtime_phases().server_time_seconds();
    sync(ctx, AccountSync::Data { accept_gzip, phase_now }).await
}
pub(crate) async fn sync_status(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    sync(ctx, AccountSync::Status).await
}
pub(crate) async fn sync_push_message(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    sync(ctx, AccountSync::Push).await
}
pub(crate) async fn online_ping(_ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    json_ok(br#"{"alertTime":600,"interval":120,"message":"OK","result":0,"timeLeft":-1}"#.to_vec())
}

pub(crate) async fn online_loginout(
    ctx: PostContext<'_>,
    req: Result<request::OnlineLoginoutRequest, BodyError>,
) -> PlayerResponse {
    if ctx.state.auth_mode() == crate::AuthMode::Managed {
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
        let secret = ctx.loginout_secret.as_ref().and_then(|v| v.to_str().ok());
        if !secret.is_some_and(|secret| {
            accounts.notify_game_session(&ctx.uid, secret, &req.token, logout)
        }) {
            return unauthorized();
        }
    }
    json_ok(br#"{"result":0}"#.to_vec())
}

pub(crate) async fn admin_cheat(_ctx: PostContext<'_>, _: request::CheatRequest) -> PlayerResponse {
    json_ok(br#"{"status":0,"result":0}"#.to_vec())
}
pub(crate) async fn admin_get_version(_ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    json_ok(
        concat!(
            r#"{"status":0,"result":0,"version":""#,
            env!("CARGO_PKG_VERSION"),
            r#""}"#
        )
        .as_bytes()
        .to_vec(),
    )
}

pub(crate) fn is_account_capture_path(path: &str) -> bool {
    dtnext_contract::find_endpoint(dtnext_contract::Method::Post, path)
        .and_then(|endpoint| endpoint.post_route())
        .is_some_and(is_account_handler)
}

pub(in crate::server) fn is_account_handler(post: PostRoute) -> bool {
    use dtnext_contract::handler::Account::*;
    matches!(
        post,
        PostRoute::Sdk(_)
            | PostRoute::Account(CaptchaRegister | Login | OnlineLoginout | OnlinePing)
    )
}
