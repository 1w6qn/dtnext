use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Body as HttpBody, Incoming};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;

use dtnext_contract::handler::Account::OnlineLoginout;
use dtnext_contract::handler::{Arkhub, Multiplay};
use dtnext_contract::handler::Payments;
use dtnext_contract::{PostRoute, Route};
use dtnext_config::clock::Clock;
use dtnext_shard::{PlayerOperation, ShardResult};

use crate::state::ServerState;

mod activities {
    pub(super) mod act3d0;
    pub(super) mod act12d6;
    pub(super) mod act12side;
    pub(super) mod act13side;
    pub(super) mod act17side;
    pub(super) mod act20side;
    pub(super) mod act21side;
    pub(super) mod act24side;
    pub(super) mod firework_workshop;
    pub(super) mod act42d0;
    pub(super) mod act46side;
    pub(super) mod act_dp;
    pub(super) mod arcade;
    pub(super) mod arkodc;
    pub(super) mod fifth_anniv;
    pub(super) mod halfidle;
    pub(super) mod mainline_bp;
    pub(super) mod missions;
    pub(super) mod story_collection_legacy;
}

mod game_modes {
    pub(super) mod boss_rush;
    pub(super) mod rlv2;

    macro_rules! sandbox_command {
        ($name:ident, $request:ident, $action:ident $(, $wire:literal => $field:ident)* $(,)?) => {
            pub(crate) async fn $name(ctx: PostContext<'_>, req: request::$request) -> PlayerResponse {
                let args = json!({"topicId": req.topic_id $(, $wire: req.$field)*});
                ctx.player()
                    .execute(SandboxCommand { action: Action::$action, args })
                    .await
            }
        };
    }

    use sandbox_command;

    pub(super) mod sandbox_v2;
    pub(super) mod sandbox_v3;
}

mod multiplayer {
    pub(super) mod autochess;
    pub(super) mod autochess_verify1;
    pub(super) mod enemy_duel;
    pub(super) mod football;
    pub(super) mod interlock;
    pub(super) mod invite;
    pub(super) mod multiplay;
    pub(super) mod multiplay_v3;
    pub(super) mod multiplay_verify2;
    pub(super) mod team_quest;

    fn decode_reply<T: serde::de::DeserializeOwned + 'static>(
        result: Option<dtnext_shard::ShardResult>,
        decode_error: Option<&'static str>,
    ) -> Result<T, crate::bindings::PlayerResponse> {
        let Some(Ok(reply)) = result else {
            return Err(super::shard_reply(result, 200));
        };
        dtnext_json::from_slice(&reply.bytes).map_err(|error| {
            if let Some(message) = decode_error {
                tracing::error!(%error, "{message}");
            }
            super::service_unavailable()
        })
    }
}

pub(crate) mod assist;
mod building;
mod handlers;
pub(crate) use handlers::{GetContext, PostContext};
pub(crate) use handlers::account::is_account_capture_path;
use handlers::battle_support::{finish_battle_reply, resolve_assist_snapshot, resolve_battle_assist, start_battle_assist};
pub(crate) mod external_pay;
mod social;

// JSON battle reports and replays need room for their wire encoding and envelope.
const POST_BODY_LIMIT: usize = 16 * 1024 * 1024;
const POST_BODY_TIMEOUT: Duration = Duration::from_secs(30);

/// 启动 HTTP 服务：接受连接并为每个连接起一个 task。
pub async fn serve(
    listener: TcpListener,
    clock: Clock,
    state: Arc<ServerState>,
    assets: Option<Arc<crate::assets::Distribution>>,
    plugins: Option<Arc<crate::plugin_delivery::PluginDelivery>>,
    client_lua_console: bool,
) -> std::io::Result<()> {
    let local_game = listener.local_addr()?.ip() == std::net::Ipv4Addr::LOCALHOST;
    let mut connections = tokio::task::JoinSet::new();
    loop {
        let (stream, peer) = tokio::select! {
            accepted = listener.accept() => accepted?,
            _ = connections.join_next(), if !connections.is_empty() => continue,
        };
        let io = TokioIo::new(stream);
        let state = Arc::clone(&state);
        let assets = assets.clone();
        let plugins = plugins.clone();
        connections.spawn(async move {
            let service = service_fn(move |req| {
                let state = Arc::clone(&state);
                let assets = assets.clone();
                let plugins = plugins.clone();
                async move {
                    if req.uri().path() == "/dtnext/client-lua-console/v1" {
                        let allowed = local_game
                            && client_lua_console
                            && peer.ip().is_loopback()
                            && req.method() == http::Method::HEAD;
                        let builder = Response::builder().header(http::header::CACHE_CONTROL, "no-store");
                        let builder = if allowed {
                            builder.status(204).header("X-DTNext-Lua-Console", "1")
                        } else {
                            builder.status(404)
                        };
                        let body = Full::new(Bytes::new()).map_err(|never| match never {}).boxed_unsync();
                        return Ok(builder.body(body).expect("client console capability response"));
                    }
                    if let Some(plugins) = plugins {
                        if let Some(response) = crate::plugin_delivery::PluginDelivery::route(plugins, &req).await {
                            return Ok(response);
                        }
                    }
                    if let Some(assets) = assets {
                        if let Some(response) = assets.route(&req).await {
                            return Ok(response);
                        }
                    }
                    handle(req, clock, state).await.map(|response| {
                        response.map(|body| body.map_err(|never| match never {}).boxed_unsync())
                    })
                }
            });
            if let Err(err) = hyper::server::conn::http1::Builder::new()
                .keep_alive(true)
                .serve_connection(io, service)
                .await
            {
                tracing::debug!(%peer, error = %err, "connection closed");
            }
        });
    }
}

fn is_appstore_payment(post: PostRoute) -> bool {
    matches!(
        post,
        PostRoute::Payments(Payments::AppstoreUnavailable)
    )
}

/// App Store SDK 请求可能携带支付收据及账号 token，整个请求不入抓包环。
pub(crate) fn is_appstore_payment_path(path: &str) -> bool {
    path.starts_with("/pay/")
        && dtnext_contract::find_endpoint(dtnext_contract::Method::Post, path)
            .and_then(|endpoint| endpoint.post_route())
            .is_some_and(is_appstore_payment)
}

/// 请求入口：先记抓包草稿，路由完成后回填状态码/耗时/响应体。
async fn handle(
    req: Request<Incoming>,
    clock: Clock,
    state: Arc<ServerState>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    if dtnext_ops::gold::is_credential_path(req.uri().path())
        || is_account_capture_path(req.uri().path())
        || is_appstore_payment_path(req.uri().path())
        || req.uri().path().starts_with("/pay/external/")
        || matches!(req.uri().path(), "/pay/createOrder" | "/pay/createOrderV2")
        || matches!(req.uri().path(), "/pixelArt/review" | "/activity/arkhub/getPixelArt" | "/activity/arkhub/pixel")
    {
        let mut draft = crate::capture::CaptureDraft::disabled();
        let mut response = handle_inner(req, clock, state, &mut draft).await?;
        response.headers_mut().insert(hyper::header::CACHE_CONTROL, hyper::header::HeaderValue::from_static("no-store"));
        response.headers_mut().insert(hyper::header::REFERRER_POLICY, hyper::header::HeaderValue::from_static("no-referrer"));
        return Ok(response);
    }
    if !state.capture().enabled() {
        return handle_inner(req, clock, state, &mut crate::capture::CaptureDraft::disabled()).await;
    }
    let started = std::time::Instant::now();
    let header_uid = req
        .headers()
        .get("uid")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());
    let user_agent = req
        .headers()
        .get(hyper::header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());
    let mut draft = state.capture().begin(
        req.method().as_str(),
        req.uri().path(),
        req.uri().query().unwrap_or_default(),
        header_uid,
        user_agent,
    );
    let resp = handle_inner(req, clock, Arc::clone(&state), &mut draft)
        .await
        .unwrap_or_else(|never| match never {});
    let status = resp.status().as_u16();
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let (resp_bytes, captured_small) = match HttpBody::size_hint(resp.body()).exact() {
        Some(size) => (size as usize, size <= state.capture().body_limit() as u64),
        None => (0usize, false),
    };
    if !captured_small {
        // 大包/未知长度只记大小，避免把 syncData 级别的响应每次复制一份。
        state
            .capture()
            .finish(draft, status, resp_bytes, None, elapsed_ms);
        return Ok(resp);
    }
    let (parts, body) = resp.into_parts();
    let bytes = match body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => Bytes::new(),
    };
    state
        .capture()
        .finish(draft, status, bytes.len(), Some(&bytes), elapsed_ms);
    Ok(Response::from_parts(parts, Full::new(bytes)))
}

async fn handle_inner(
    req: Request<Incoming>,
    clock: Clock,
    state: Arc<ServerState>,
    draft: &mut crate::capture::CaptureDraft,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let method = req.method().clone();

    let request_path = req.uri().path();
    let Some(endpoint) = contract_endpoint(&method, request_path) else {
        return Ok(not_found(&method, request_path));
    };
    let path = endpoint.path;
    let post = match endpoint.route {
        Some(Route::Get(get)) => {
            let ctx = GetContext { endpoint, state: &state, now: clock.server_time_seconds() };
            return Ok(handlers::dispatch_get(get, ctx, req.uri().query().unwrap_or_default()).await);
        }
        Some(Route::Post(post)) => post,
        None => return Ok(not_found(&method, path)),
    };

    let uid = if endpoint.auth {
        let Some(uid) = authenticate(&req, &state) else {
            let mut response = unauthorized();
            if !req.body().is_end_stream() {
                response.headers_mut().insert(
                    hyper::header::CONNECTION,
                    hyper::header::HeaderValue::from_static("close"),
                );
            }
            return Ok(response);
        };
        uid
    } else {
        String::new()
    };
    let accept_gzip = req
        .headers()
        .get(hyper::header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.as_bytes().windows(4).any(|part| part.eq_ignore_ascii_case(b"gzip")))
        .unwrap_or(false);
    let review_pixel_art = post == PostRoute::Arkhub(Arkhub::ReviewPixelArt);
    let arkhub = path.starts_with("/activity/arkhub/") || review_pixel_art;
    let gallery = path.starts_with("/gallery/");
    let has_media_body = arkhub || gallery;
    let content_type = if has_media_body {
        req.headers().get(hyper::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string()
    } else {
        String::new()
    };
    let authority = req.headers().get(hyper::header::HOST).and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<http::uri::Authority>().ok()).filter(|v| !v.as_str().contains('@'));
    let host = authority.as_ref().map_or("", |authority| authority.host());
    let origin = if has_media_body {
        authority.as_ref()
            .map(|authority| format!("{}://{authority}", req.uri().scheme_str().unwrap_or("http"))).unwrap_or_default()
    } else {
        String::new()
    };
    let external = path.starts_with("/pay/external/");
    let payment_request = external || matches!(post, PostRoute::Payments(Payments::CreateOrder | Payments::CreateOrderV2));
    let external_headers = payment_request.then(|| req.headers().clone());
    let pixel_reviewer = review_pixel_art && state.arkhub_pixel_reviewer(req.headers());
    let multiplay_log = post == PostRoute::Multiplay(Multiplay::UploadClientLog);
    let sdk_sensitive = handlers::account::is_account_handler(post);
    let loginout_secret = (post == PostRoute::Account(OnlineLoginout) && state.auth_mode() == crate::AuthMode::Managed)
        .then(|| req.headers().get("secret").cloned())
        .flatten();
    let limit = if sdk_sensitive {
        8 * 1024
    } else if payment_request || is_appstore_payment(post) {
        external_pay::BODY_LIMIT
    } else if arkhub {
        crate::arkhub::BODY_LIMIT
    } else if gallery {
        crate::gallery::BODY_LIMIT
    } else if multiplay_log {
        multiplayer::multiplay::UPLOAD_BODY_LIMIT
    } else {
        POST_BODY_LIMIT
    };
    // 完整消费正常请求体以保留 HTTP/1.1 keep-alive。
    let Some(body) = read_body(req.into_body(), limit).await else {
        let mut response = bad_request();
        response.headers_mut().insert(
            hyper::header::CONNECTION,
            hyper::header::HeaderValue::from_static("close"),
        );
        return Ok(response);
    };
    // SDK 请求和客户端诊断日志可能携带个人资料，抓包仅保留请求体字节数。
    if payment_request || sdk_sensitive || post == PostRoute::Arkhub(Arkhub::SavePixelArt) || multiplay_log {
        draft.omit_request_body(body.len());
    } else {
        draft.set_request_body(&body);
    }

    if path == "/templateShop/buyGood" {
        if let Err(error) = dtnext_contract::request::TemplateBuyGoodRequest::parse(&body) {
            // This error contains only a static field/check name, never values or headers.
            tracing::warn!(reason = %error, "template shop purchase request rejected by contract");
        }
    }
    draft.set_uid(&uid);

    Ok(handlers::dispatch(post, PostContext {
        endpoint,
        clock,
        state,
        uid,
        accept_gzip,
        content_type,
        origin,
        host,
        external_headers,
        pixel_reviewer,
        loginout_secret,
    }, body).await)
}

fn contract_endpoint(method: &Method, path: &str) -> Option<&'static dtnext_contract::Endpoint> {
    let contract_method = match *method {
        Method::GET => dtnext_contract::Method::Get,
        Method::POST => dtnext_contract::Method::Post,
        _ => return None,
    };
    dtnext_contract::find_endpoint(contract_method, path)
}

/// 统一的 400 响应体（与旧行为逐字节一致）。
pub(crate) fn bad_request() -> Response<Full<Bytes>> {
    error_response(dtnext_contract::errors::BAD_REQUEST)
}
/// 校验请求凭据并返回玩家 uid。
fn authenticate(req: &Request<Incoming>, state: &ServerState) -> Option<String> {
    let uid = req.headers().get("uid").and_then(|v| v.to_str().ok());
    let secret = req.headers().get("secret").and_then(|v| v.to_str().ok());
    state.authenticate(uid, secret)
}

/// 投递到 uid 所属分片并等待响应（分片内同步执行；reactor 不阻塞其它连接）。
pub(crate) async fn send_to_shard<C: PlayerOperation>(
    state: &ServerState,
    uid: &str,
    now: i64,
    operation: C,
) -> Option<ShardResult<C::Output>> {
    state.handle_for(uid).execute(uid, now, operation).await.ok()
}

/// 统一错误响应：状态码与 body 都来自契约表（contracts/errors.json）。
fn error_response(def: dtnext_contract::errors::ErrorDef) -> Response<Full<Bytes>> {
    json_status(
        StatusCode::from_u16(def.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        def.body.as_bytes().to_vec(),
    )
}

pub(crate) fn service_unavailable() -> Response<Full<Bytes>> {
    error_response(dtnext_contract::errors::SHARD_UNAVAILABLE)
}

fn unauthorized() -> Response<Full<Bytes>> {
    error_response(dtnext_contract::errors::MISSING_SECRET)
}

/// 把分片结果写成 HTTP 响应（成功状态码取自契约表：200 普通 / 202 building 批量端点）。
pub(crate) fn shard_reply(result: Option<ShardResult>, status: u16) -> Response<Full<Bytes>> {
    let success = if status == 202 {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    match result {
        Some(Ok(reply)) => json_encoded_status(success, reply.bytes, reply.gzip),
        Some(Err(err)) => json_status(
            StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            err.body.to_vec(),
        ),
        None => service_unavailable(),
    }
}

/// 指定状态码的按需 gzip JSON 响应。
fn json_encoded_status(status: StatusCode, body: Bytes, gzip: bool) -> Response<Full<Bytes>> {
    let mut builder = Response::builder().status(status).header(
        hyper::header::CONTENT_TYPE,
        "application/json; charset=utf-8",
    );
    if gzip {
        builder = builder.header(hyper::header::CONTENT_ENCODING, "gzip");
    }
    builder.body(Full::new(body)).expect("valid response")
}

async fn read_body(body: Incoming, limit: usize) -> Option<Bytes> {
    if body.size_hint().lower() > limit as u64 {
        return None;
    }
    let result = tokio::time::timeout(POST_BODY_TIMEOUT, Limited::new(body, limit).collect()).await;
    Some(result.ok()?.ok()?.to_bytes())
}


fn json_ok(body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::OK)
        .header(
            hyper::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
        .body(Full::new(Bytes::from(body)))
        .expect("valid response")
}

pub(crate) fn json_status(status: StatusCode, body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(
            hyper::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
        .body(Full::new(Bytes::from(body)))
        .expect("valid response")
}

/// 复刻 Express 默认 404（旧实现行为：未匹配方法与路径返回 HTML）。
pub(crate) fn not_found(method: &Method, path: &str) -> Response<Full<Bytes>> {
    let text = format!("Cannot {} {}", method, path);
    let body = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Error</title>\n</head>\n<body>\n<pre>{}</pre>\n</body>\n</html>\n",
        text
    );
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(hyper::header::CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Full::new(Bytes::from(body.into_bytes())))
        .expect("valid response")
}
