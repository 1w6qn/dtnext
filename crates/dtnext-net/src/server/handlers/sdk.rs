use std::{future::Future, sync::Arc};

use anyhow::Result;
use dtnext_contract::{handler::Sdk, request};
use serde_json::{json, Value};

use crate::bindings::PlayerResponse;
use crate::server::{json_ok, service_unavailable, unauthorized, PostContext};
use crate::user_accounts::Accounts;
use crate::AuthMode;

const SDK_ERROR: i64 = 65_535;
const UNSUPPORTED_MESSAGE: &str = "本地开发服务不提供官方账号注册、短信、实名、改密、改绑或官方协议确认";
const ACCOUNT_ERROR_MESSAGE: &str = "本地账户请求未通过：请核对凭据、验证码或服务配置后重试";

fn reply(value: Value) -> PlayerResponse {
    json_ok(value.to_string().into_bytes())
}

fn rejected(handler: Sdk, message: &str, code: &str) -> PlayerResponse {
    // 拒绝回执沿用各客户端响应类声明的说明字段。
    reply(match handler {
        Sdk::UserAuthenticateIdentity | Sdk::UserCheckIdCard => {
            json!({"result": SDK_ERROR, "message": message})
        }
        Sdk::UserSendSmsCode => json!({"result": SDK_ERROR, "code": code}),
        Sdk::UserRegister
        | Sdk::UserChangePassword
        | Sdk::UserChangePhone
        | Sdk::UserChangePhoneCheck => {
            json!({"result": SDK_ERROR, "errMsg": message})
        }
        _ => json!({"result": SDK_ERROR}),
    })
}

async fn managed<F>(
    ctx: PostContext<'_>,
    handler: Sdk,
    operation: impl FnOnce(Arc<Accounts>) -> F,
) -> PlayerResponse
where
    F: Future<Output = Result<Value>>,
{
    if ctx.state.auth_mode() != AuthMode::Managed {
        return rejected(handler, UNSUPPORTED_MESSAGE, "LOCAL_SERVICE_UNSUPPORTED");
    }
    let Some(accounts) = &ctx.state.accounts else {
        return service_unavailable();
    };
    match operation(Arc::clone(accounts)).await {
        Ok(value) => reply(value),
        Err(_) if handler == Sdk::UserAuth => unauthorized(),
        Err(_) => rejected(handler, ACCOUNT_ERROR_MESSAGE, "LOCAL_ACCOUNT_REQUEST_FAILED"),
    }
}

async fn blocking<R: Send + 'static>(
    ctx: PostContext<'_>,
    handler: Sdk,
    req: R,
    operation: fn(&Accounts, R) -> Result<Value>,
) -> PlayerResponse {
    managed(ctx, handler, |accounts| accounts.blocking(handler, req, operation)).await
}

pub(crate) async fn user_auth(ctx: PostContext<'_>, req: request::UserAuthRequest) -> PlayerResponse {
    if ctx.state.auth_mode() == AuthMode::Managed {
        return blocking(ctx, Sdk::UserAuth, req, Accounts::auth).await;
    }
    let Some(token) = req.token else {
        return unauthorized();
    };
    // sdk_uid 允许兼容回退，验证本机会话必须检查实际凭据。
    if ctx.state.authenticate(Some(&ctx.state.uid), Some(&token)).is_none() {
        return unauthorized();
    }
    reply(json!({
        "uid": ctx.state.uid, "isAuthenticate": false, "isMinor": false,
        "isGuest": true, "needAuthenticate": false,
        "isLatestUserAgreement": false, "localOnly": true,
    }))
}

pub(crate) async fn user_login(ctx: PostContext<'_>, req: request::UserLoginRequest) -> PlayerResponse {
    if ctx.state.auth_mode() == AuthMode::Managed {
        return blocking(ctx, Sdk::UserLogin, req, Accounts::password_login).await;
    }
    let account = req.account.unwrap_or_default();
    let password = req.password.unwrap_or_default();
    if account != ctx.state.uid {
        return reply(json!({"result": 4}));
    }
    if ctx.state.authenticate(Some(&account), Some(&password)).is_none() {
        return reply(json!({"result": 1}));
    }
    // LoginResponse 的 issuedAt/expiresIn 是 DateTime，缺省由客户端处理。
    reply(json!({
        "result": 0, "uid": ctx.state.uid, "role": 1, "token": ctx.state.secret,
        "isAuthenticate": false, "isMinor": false, "needAuthenticate": false,
        "isLatestUserAgreement": false, "localOnly": true,
    }))
}

pub(crate) async fn user_guest_login(
    ctx: PostContext<'_>,
    _: request::UserGuestLoginRequest,
) -> PlayerResponse {
    if ctx.state.auth_mode() == AuthMode::Managed {
        return if ctx.state.accounts.is_some() {
            reply(json!({"result": SDK_ERROR}))
        } else {
            service_unavailable()
        };
    }
    let now = ctx.clock.server_time_seconds();
    reply(json!({
        "result": 0, "message": "仅本地开发会话", "uid": ctx.state.uid,
        "role": 1, "token": ctx.state.secret, "issueAt": now,
        "expiresIn": now.saturating_add(2_592_000), "isLatestUserAgreement": false,
        "captchaTips": "", "localOnly": true,
    }))
}

pub(crate) async fn user_send_sms_code(
    ctx: PostContext<'_>,
    req: request::UserSendSmsCodeRequest,
) -> PlayerResponse {
    managed(ctx, Sdk::UserSendSmsCode, |accounts| accounts.send_sms(req)).await
}

pub(crate) async fn user_authenticate_identity(
    ctx: PostContext<'_>,
    req: request::UserAuthenticateIdentityRequest,
) -> PlayerResponse {
    managed(ctx, Sdk::UserAuthenticateIdentity, |accounts| accounts.verify_identity(req)).await
}

pub(crate) async fn user_login_by_sms_code(
    ctx: PostContext<'_>,
    req: request::UserLoginBySmsRequest,
) -> PlayerResponse {
    blocking(ctx, Sdk::UserLoginBySmsCode, req, Accounts::login_by_sms).await
}

pub(crate) async fn user_register(
    ctx: PostContext<'_>,
    req: request::UserRegisterRequest,
) -> PlayerResponse {
    blocking(ctx, Sdk::UserRegister, req, Accounts::register).await
}

pub(crate) async fn user_check_id_card(
    ctx: PostContext<'_>,
    req: request::UserCheckIdCardRequest,
) -> PlayerResponse {
    blocking(ctx, Sdk::UserCheckIdCard, req, Accounts::check_id_card).await
}

pub(crate) async fn user_update_agreement(
    ctx: PostContext<'_>,
    req: request::UserUpdateAgreementRequest,
) -> PlayerResponse {
    blocking(ctx, Sdk::UserUpdateAgreement, req, Accounts::update_agreement).await
}

pub(crate) async fn user_change_password(
    ctx: PostContext<'_>,
    req: request::UserChangePasswordRequest,
) -> PlayerResponse {
    blocking(ctx, Sdk::UserChangePassword, req, Accounts::change_password).await
}

pub(crate) async fn user_change_phone(
    ctx: PostContext<'_>,
    req: request::UserChangePhoneRequest,
) -> PlayerResponse {
    blocking(ctx, Sdk::UserChangePhone, req, Accounts::change_phone).await
}

pub(crate) async fn user_change_phone_check(
    ctx: PostContext<'_>,
    req: request::UserChangePhoneCheckRequest,
) -> PlayerResponse {
    blocking(ctx, Sdk::UserChangePhoneCheck, req, Accounts::change_phone_check).await
}
