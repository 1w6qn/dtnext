use super::*;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
        clock,
        state,
        uid,
        body,
        endpoint,
        accept_gzip,
        loginout_secret,
        ..
    } = ctx;
    match handler {
        Handler::Login => {
            let token = dtnext_contract::request::LoginRequest::parse(&body)
                .ok()
                .and_then(|req| req.token)
                .unwrap_or_default();
            Ok(json_ok(state.login_body(&token)))
        }
        // SDK 兼容端点只提供本地开发会话，不接管官方账号、短信、实名或协议状态。
        // HGSDK/XDSDK require a real challenge in data on success.
        Handler::CaptchaRegister => Ok(json_status(
            StatusCode::SERVICE_UNAVAILABLE,
            dtnext_contract::errors::body_with_msg(
                dtnext_contract::errors::SHARD_ERROR,
                "本机服务未配置游客注册人机验证",
            ),
        )),
        Handler::UserAuth
        | Handler::UserLogin
        | Handler::UserAuthenticateIdentity
        | Handler::UserCheckIdCard
        | Handler::UserUpdateAgreement
        | Handler::UserSendSmsCode
        | Handler::UserLoginBySmsCode
        | Handler::UserChangePassword
        | Handler::UserChangePhone
        | Handler::UserChangePhoneCheck
        | Handler::UserRegister
        | Handler::UserGuestLogin => Ok(user_sdk_response(
            handler,
            &body,
            &state,
            clock.server_time_seconds(),
        ).await),
        Handler::SyncData => {
            let ts = clock.server_time_seconds();
            social::social_reconcile(&state, &uid, ts).await;
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SyncData {
                uid: uid_for_shard,
                ts,
                accept_gzip,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SyncStatus => {
            let ts = clock.server_time_seconds();
            social::social_reconcile(&state, &uid, ts).await;
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SyncStatus {
                uid: uid_for_shard,
                ts,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SyncPushMessage => {
            let ts = clock.server_time_seconds();
            social::social_reconcile(&state, &uid, ts).await;
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SyncPushMessage {
                uid: uid_for_shard,
                ts,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::OnlinePing => Ok(json_ok(
            br#"{"alertTime":600,"interval":120,"message":"OK","result":0,"timeLeft":-1}"#.to_vec(),
        )),
        Handler::OnlineLoginout => {
            if state.auth_mode() == crate::AuthMode::Managed {
                let Ok(request) = dtnext_contract::request::OnlineLoginoutRequest::parse(&body) else {
                    return Ok(bad_request());
                };
                // HGSDK sends type=1 on login and type=0 on logout.
                let logout = match request.transition {
                    0 => true,
                    1 => false,
                    _ => return Ok(bad_request()),
                };
                let Some(accounts) = &state.accounts else {
                    return Ok(service_unavailable());
                };
                let secret = loginout_secret.as_ref().and_then(|value| value.to_str().ok());
                if !secret.is_some_and(|secret| accounts.notify_game_session(&uid, secret, &request.token, logout)) {
                    return Ok(unauthorized());
                }
            }
            Ok(json_ok(br#"{"result":0}"#.to_vec()))
        }
        Handler::AdminCheat => {
            let Some(_req) = dtnext_contract::request::CheatRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            Ok(json_ok(br#"{"status":0,"result":0}"#.to_vec()))
        }
        Handler::AdminGetVersion => Ok(json_ok(
            concat!(r#"{"status":0,"result":0,"version":""#, env!("CARGO_PKG_VERSION"), r#""}"#)
                .as_bytes().to_vec(),
        )),
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}

/// 无字段的 buyAp/checkIn 也必须收到 JSON 对象；不能接受 null 或损坏正文。
pub(in crate::server) fn valid_user_body(path: &str, body: &[u8]) -> bool {
    !path.starts_with("/user/")
        || dtnext_json::from_slice::<serde_json::Map<String, serde_json::Value>>(body).is_ok()
}

/// `/user` 的 SDK 兼容域；与带 secret header 的玩家业务端点分开处理。
pub(crate) fn is_account_capture_path(path: &str) -> bool {
    dtnext_contract::find_endpoint(dtnext_contract::Method::Post, path)
        .is_some_and(|endpoint| {
            endpoint.handler.is_some_and(is_account_handler)
        })
}

pub(in crate::server) fn is_account_handler(handler: Handler) -> bool {
    matches!(handler, Handler::CaptchaRegister | Handler::Login | Handler::OnlineLoginout | Handler::OnlinePing)
        || is_user_sdk_handler(handler)
}

fn is_user_sdk_handler(handler: Handler) -> bool {
    matches!(
        handler,
        Handler::UserAuth
            | Handler::UserLogin
            | Handler::UserAuthenticateIdentity
            | Handler::UserCheckIdCard
            | Handler::UserUpdateAgreement
            | Handler::UserSendSmsCode
            | Handler::UserLoginBySmsCode
            | Handler::UserChangePassword
            | Handler::UserChangePhone
            | Handler::UserChangePhoneCheck
            | Handler::UserRegister
            | Handler::UserGuestLogin
    )
}

/// PC 2.7.91 `HGSDK.ResultCode.UNKNOWN`。SDK 整数结果不使用游戏业务的 ExaminResultType。
const USER_SDK_UNSUPPORTED: i64 = 65_535;
const USER_SDK_UNSUPPORTED_MESSAGE: &str =
    "本地开发服务不提供官方账号注册、短信、实名、改密、改绑或官方协议确认";

/// SDK 的旧契约曾为 lenient，不能用解析失败后的默认对象继续登录。
/// 请求 captcha 在 PC 2.7.91 是 string，响应 captcha 才是 JObject。
fn user_sdk_request(
    handler: Handler,
    bytes: &[u8],
) -> Result<dtnext_contract::Body, dtnext_contract::BodyError> {
    let body = dtnext_contract::Body::parse(bytes, dtnext_contract::BodyMode::StrictObject)?;
    let fields: &[&'static str] = match handler {
        Handler::UserAuth | Handler::UserUpdateAgreement | Handler::UserChangePhoneCheck => &["token"],
        Handler::UserLogin => &["account", "password", "deviceId", "captcha"],
        Handler::UserAuthenticateIdentity => &["token", "name", "idCardNum", "captcha"],
        Handler::UserCheckIdCard => &["token", "idCardNum"],
        Handler::UserSendSmsCode => &["account", "captcha"],
        Handler::UserLoginBySmsCode => &["account", "smsCode", "deviceId", "captcha"],
        Handler::UserChangePassword => &["token", "newPassword", "phoneCode"],
        Handler::UserChangePhone => &["token", "phoneCode", "newPhone", "newPhoneCode"],
        Handler::UserRegister => &[
            "account", "password", "smsCode", "deviceId", "captcha",
        ],
        Handler::UserGuestLogin => &["deviceId", "captcha"],
        _ => return Err(dtnext_contract::BodyError::Malformed),
    };
    for &field in fields {
        body.string(&[field])?;
    }
    // HGSDK PlatformKey may be serialized as an enum name or integral value.
    if matches!(handler, Handler::UserLogin | Handler::UserLoginBySmsCode | Handler::UserRegister) {
        body.string(&["platform"]).map(|_| ()).or_else(|_| body.i64(&["platform"]).map(|_| ()))?;
    }
    if handler == Handler::UserSendSmsCode {
        body.i64(&["type"])?;
    }
    Ok(body)
}

/// 只提供配置账号的本地会话。没有账号库或外部服务，不能声称任何官方操作成功。
/// `/account/login` 的 single/dev 游戏接入语义不在这里改动。
async fn user_sdk_response(
    handler: Handler,
    bytes: &[u8],
    state: &ServerState,
    now: i64,
) -> Response<Full<Bytes>> {
    let Ok(body) = user_sdk_request(handler, bytes) else {
        return bad_request();
    };
    if state.auth_mode() == crate::AuthMode::Managed {
        let Some(accounts) = &state.accounts else { return service_unavailable(); };
        let result = match accounts.dispatch(handler, body).await {
            Ok(value) => value,
            Err(_) if handler == Handler::UserAuth => return unauthorized(),
            Err(_) => crate::user_accounts::failure(handler),
        };
        return json_ok(result.to_string().into_bytes());
    }
    match handler {
        Handler::UserAuth => {
            let Ok(Some(token)) = body.string(&["token"]) else {
                return unauthorized();
            };
            // sdk_uid 的旧兼容回退会把任意 token 当固定账号，不能用来验证会话。
            if state.authenticate(Some(&state.uid), Some(&token)).is_none() {
                return unauthorized();
            }
            json_ok(
                serde_json::json!({
                    "uid": state.uid, "isAuthenticate": false, "isMinor": false,
                    "isGuest": true, "needAuthenticate": false,
                    "isLatestUserAgreement": false, "localOnly": true,
                })
                .to_string()
                .into_bytes(),
            )
        }
        Handler::UserLogin => {
            let account = body.string(&["account"]).ok().flatten().unwrap_or_default();
            let password = body.string(&["password"]).ok().flatten().unwrap_or_default();
            if account != state.uid {
                return json_ok(br#"{"result":4}"#.to_vec());
            }
            if state.authenticate(Some(&account), Some(&password)).is_none() {
                return json_ok(br#"{"result":1}"#.to_vec());
            }
            // LoginResponse 的 issuedAt/expiresIn 是 DateTime；保持缺省，不写入整数秒。
            json_ok(
                serde_json::json!({
                    "result": 0, "uid": state.uid, "role": 1, "token": state.secret,
                    "isAuthenticate": false, "isMinor": false, "needAuthenticate": false,
                    "isLatestUserAgreement": false, "localOnly": true,
                })
                .to_string()
                .into_bytes(),
            )
        }
        Handler::UserGuestLogin => json_ok(
            serde_json::json!({
                "result": 0, "message": "仅本地开发会话", "uid": state.uid,
                "role": 1, "token": state.secret, "issueAt": now,
                "expiresIn": now.saturating_add(2_592_000),
                "isLatestUserAgreement": false, "captchaTips": "", "localOnly": true,
            })
            .to_string()
            .into_bytes(),
        ),
        _ => json_ok(user_sdk_unsupported_body(handler)),
    }
}

fn user_sdk_unsupported_body(handler: Handler) -> Vec<u8> {
    // 只写各客户端响应类实际声明的说明字段；拒绝响应不返回 uid/token 或认证成功标志。
    let value = match handler {
        Handler::UserAuthenticateIdentity | Handler::UserCheckIdCard => serde_json::json!({
            "result": USER_SDK_UNSUPPORTED, "message": USER_SDK_UNSUPPORTED_MESSAGE,
        }),
        Handler::UserSendSmsCode => serde_json::json!({
            "result": USER_SDK_UNSUPPORTED, "code": "LOCAL_SERVICE_UNSUPPORTED",
        }),
        Handler::UserRegister
        | Handler::UserChangePassword
        | Handler::UserChangePhone
        | Handler::UserChangePhoneCheck => serde_json::json!({
            "result": USER_SDK_UNSUPPORTED, "errMsg": USER_SDK_UNSUPPORTED_MESSAGE,
        }),
        _ => serde_json::json!({"result": USER_SDK_UNSUPPORTED}),
    };
    value.to_string().into_bytes()
}
