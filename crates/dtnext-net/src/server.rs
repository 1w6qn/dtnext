use std::convert::Infallible;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;

use dtnext_core::{respond, Clock};
use dtnext_shard::{ShardRequest, ShardResult};

use crate::state::ServerState;

/// 启动 HTTP 服务：接受连接并为每个连接起一个 task。
pub async fn serve(
    listener: TcpListener,
    clock: Clock,
    state: Arc<ServerState>,
) -> std::io::Result<()> {
    loop {
        let (stream, peer) = listener.accept().await?;
        let io = TokioIo::new(stream);
        let clock = clock;
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let service = service_fn(move |req| {
                let state = Arc::clone(&state);
                async move { handle(req, clock, state).await }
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

async fn handle(
    req: Request<Incoming>,
    clock: Clock,
    state: Arc<ServerState>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let method = req.method().clone();
    let path = req.uri().path().to_owned();

    if method == Method::GET {
        // 契约表是路由与实现的唯一映射来源；M0 只接了 server_time 两个端点。
        if let Some(endpoint) = dtnext_contract::find_by_path(&path) {
            if endpoint.method == dtnext_contract::Method::Get && endpoint.implemented {
                match endpoint.path {
                    "/general/v1/server_time" => {
                        return Ok(json_ok(respond::server_time_body(clock.server_time_seconds())))
                    }
                    "/auth/general/v1/server_time" => {
                        return Ok(json_ok(respond::server_time_body_auth(
                            clock.server_time_seconds(),
                        )))
                    }
                    _ => {}
                }
            }
        }
    }

    if method == Method::POST {
        // HTTP/1.1 keep-alive 要求请求体被读完；hyper 1.x 在 body 未消费时会关闭连接，
        // 复用连接的客户端（包括真实游戏客户端）会看到 connection closed 抖动。
        // 因此所有 POST 分支统一先取凭据/压缩偏好，再一次性读完 body，最后分发。
        let uid = authenticate(&req, &state);
        let accept_gzip = req
            .headers()
            .get(hyper::header::ACCEPT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_ascii_lowercase().contains("gzip"))
            .unwrap_or(false);
        let body = read_body(req).await;

        match path.as_str() {
            "/account/login" => {
                let token = serde_json::from_slice::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|v| {
                        v.get("token")
                            .and_then(|t| t.as_str())
                            .map(|s| s.to_string())
                    })
                    .unwrap_or_default();
                return Ok(json_ok(state.login_body(&token).into_bytes()));
            }
            "/account/syncData" => {
                let Some(uid) = uid else {
                    return Ok(unauthorized());
                };
                let ts = clock.server_time_seconds();
                let uid_for_shard = uid.clone();
                let out = send_to_shard(&state, &uid, |reply| ShardRequest::SyncData {
                    uid: uid_for_shard,
                    ts,
                    accept_gzip,
                    reply,
                })
                .await;
                return Ok(shard_response(out));
            }
            "/account/syncStatus" => {
                let Some(uid) = uid else {
                    return Ok(unauthorized());
                };
                let ts = clock.server_time_seconds();
                let uid_for_shard = uid.clone();
                let out = send_to_shard(&state, &uid, |reply| ShardRequest::SyncStatus {
                    uid: uid_for_shard,
                    ts,
                    reply,
                })
                .await;
                return Ok(shard_response(out));
            }
            "/account/syncPushMessage" => {
                let Some(uid) = uid else {
                    return Ok(unauthorized());
                };
                let ts = clock.server_time_seconds();
                let uid_for_shard = uid.clone();
                let out = send_to_shard(&state, &uid, |reply| ShardRequest::SyncPushMessage {
                    uid: uid_for_shard,
                    ts,
                    reply,
                })
                .await;
                return Ok(shard_response(out));
            }
            "/building/sync" => {
                let Some(uid) = uid else {
                    return Ok(unauthorized());
                };
                let ts = clock.server_time_seconds();
                let uid_for_shard = uid.clone();
                let out = send_to_shard(&state, &uid, |reply| ShardRequest::BuildingSync {
                    uid: uid_for_shard,
                    ts,
                    accept_gzip,
                    reply,
                })
                .await;
                return Ok(shard_response(out));
            }
            "/building/settleManufacture" => {
                let Some(uid) = uid else {
                    return Ok(unauthorized());
                };
                let Some((room_slot_ids, supplement)) = parse_settle_manufacture(&body) else {
                    return Ok(json_status(
                        StatusCode::BAD_REQUEST,
                        "{\"status\":1,\"msg\":\"请求体格式错误\",\"code\":\"BAD_REQUEST\"}"
                            .as_bytes()
                            .to_vec(),
                    ));
                };
                let now = clock.server_time_seconds();
                let uid_for_shard = uid.clone();
                let out = send_to_shard(&state, &uid, |reply| ShardRequest::SettleManufacture {
                    uid: uid_for_shard,
                    now,
                    room_slot_ids,
                    supplement,
                    reply,
                })
                .await;
                return Ok(shard_response(out));
            }
            "/building/assignChar" => {
                let Some(uid) = uid else {
                    return Ok(unauthorized());
                };
                let Some((room_slot_id, char_inst_ids)) = parse_assign_char(&body) else {
                    return Ok(json_status(
                        StatusCode::BAD_REQUEST,
                        "{\"status\":1,\"msg\":\"请求体格式错误\",\"code\":\"BAD_REQUEST\"}"
                            .as_bytes()
                            .to_vec(),
                    ));
                };
                let now = clock.server_time_seconds();
                let uid_for_shard = uid.clone();
                let out = send_to_shard(&state, &uid, |reply| ShardRequest::AssignChar {
                    uid: uid_for_shard,
                    now,
                    room_slot_id,
                    char_inst_ids,
                    reply,
                })
                .await;
                return Ok(shard_response(out));
            }
            "/building/batchChangeWorkChar" => {
                let Some(uid) = uid else {
                    return Ok(unauthorized());
                };
                let Some((room_slot_id, char_inst_ids)) = parse_batch_change_work_char(&body) else {
                    return Ok(json_status(
                        StatusCode::BAD_REQUEST,
                        "{\"status\":1,\"msg\":\"请求体格式错误\",\"code\":\"BAD_REQUEST\"}"
                            .as_bytes()
                            .to_vec(),
                    ));
                };
                let now = clock.server_time_seconds();
                let uid_for_shard = uid.clone();
                let out = send_to_shard(&state, &uid, |reply| ShardRequest::BatchChangeWorkChar {
                    uid: uid_for_shard,
                    now,
                    room_slot_id,
                    char_inst_ids,
                    reply,
                })
                .await;
                // 参考实现用 202 Accepted（客户端只读 body）。
                return Ok(shard_accepted(out));
            }
            "/user/useItem" => {
                let Some(uid) = uid else {
                    return Ok(unauthorized());
                };
                let Some((item_id, inst_id, count)) = parse_use_item(&body) else {
                    return Ok(json_status(
                        StatusCode::BAD_REQUEST,
                        "{\"status\":1,\"msg\":\"请求体格式错误\",\"code\":\"BAD_REQUEST\"}"
                            .as_bytes()
                            .to_vec(),
                    ));
                };
                let now = clock.server_time_seconds();
                let (tx, rx) = tokio::sync::oneshot::channel();
                let msg = ShardRequest::UseItem {
                    uid: uid.clone(),
                    now,
                    item_id,
                    inst_id,
                    count,
                    reply: tx,
                };
                if state.handle_for(&uid).send(msg).is_err() {
                    return Ok(service_unavailable());
                }
                let out = match rx.await {
                    Ok(result) => Some(result),
                    Err(_) => None,
                };
                return Ok(shard_response(out));
            }
            _ => {}
        }
    }

    Ok(not_found(&method, &path))
}

/// 校验请求凭据并返回玩家 uid。
fn authenticate(req: &Request<Incoming>, state: &ServerState) -> Option<String> {
    state.authenticate(auth_uid(req).as_deref(), auth_secret(req).as_deref())
}

/// 解析 useItem 请求体：{itemId, instId?, cnt|count}（数量可为数字或数字字符串）。
fn parse_use_item(body: &[u8]) -> Option<(String, Option<String>, i64)> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let item_id = value.get("itemId").and_then(|v| v.as_str())?.to_string();
    let inst_id = match value.get("instId") {
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    let count = value
        .get("cnt")
        .or_else(|| value.get("count"))
        .and_then(|v| match v {
            serde_json::Value::Number(n) => n.as_i64(),
            serde_json::Value::String(s) => s.parse().ok(),
            _ => None,
        })
        .unwrap_or(0);
    Some((item_id, inst_id, count))
}

/// 解析 settleManufacture 请求体：{roomSlotIdList?: string[], supplement?: number}。
/// 空 body / null 视为默认值（参考 schema 两个字段都可选）。
fn parse_settle_manufacture(body: &[u8]) -> Option<(Vec<String>, i64)> {
    let text = std::str::from_utf8(body).ok()?.trim();
    if text.is_empty() {
        return Some((Vec::new(), 0));
    }
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    if value.is_null() {
        return Some((Vec::new(), 0));
    }
    let room_slot_ids = match value.get("roomSlotIdList") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(serde_json::Value::Array(list)) => list
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => return None,
    };
    let supplement = match value.get("supplement") {
        None | Some(serde_json::Value::Null) => 0,
        Some(serde_json::Value::Number(number)) => number.as_i64()?,
        _ => return None,
    };
    Some((room_slot_ids, supplement))
}

/// 解析 assignChar 请求体：{roomSlotId: string, charInstIdList: number[]}。
///
/// 参考实现缺字段时返回业务错误 {result:1}；这里按 M0 的错误表返回 400（字段确实非法），
/// 未知房间槽位则交给规则层做 200 空 delta 的兼容处理。
fn parse_assign_char(body: &[u8]) -> Option<(String, Vec<i64>)> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let room_slot_id = value
        .get("roomSlotId")
        .and_then(|item| item.as_str())?
        .to_string();
    let list = value.get("charInstIdList")?.as_array()?;
    let mut char_inst_ids = Vec::with_capacity(list.len());
    for item in list {
        let id = match item {
            serde_json::Value::Number(number) => number.as_i64()?,
            serde_json::Value::String(text) => text.parse().ok()?,
            _ => return None,
        };
        char_inst_ids.push(id);
    }
    Some((room_slot_id, char_inst_ids))
}

/// 解析 batchChangeWorkChar 请求体：官方客户端"换班"按钮发空体 {}（全局自动换班）。
///
/// 兼容字段变体（对齐参考实现 building.schema.ts）：roomSlotId|slotId = string，
/// charInstIdList|charInstIds|list = number[]；字段可缺省。空体 / null / {} → (None, None)，
/// 字段类型不对 → None（400）。数字字符串也接受（客户端旧版本）。
fn parse_batch_change_work_char(body: &[u8]) -> Option<(Option<String>, Option<Vec<i64>>)> {
    let trimmed = trim_ascii(body);
    if trimmed.is_empty() {
        return Some((None, None));
    }
    let value: serde_json::Value = serde_json::from_slice(trimmed).ok()?;
    if value.is_null() {
        return Some((None, None));
    }
    let object = value.as_object()?;
    let room_slot_id = match object
        .get("roomSlotId")
        .or_else(|| object.get("slotId"))
    {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(text)) => Some(text.clone()),
        _ => return None,
    };
    let list_value = object
        .get("charInstIdList")
        .or_else(|| object.get("charInstIds"))
        .or_else(|| object.get("list"));
    let char_inst_ids = match list_value {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::Array(items)) => {
            let mut ids = Vec::with_capacity(items.len());
            for item in items {
                let id = match item {
                    serde_json::Value::Number(number) => number.as_i64()?,
                    serde_json::Value::String(text) => text.parse().ok()?,
                    _ => return None,
                };
                ids.push(id);
            }
            Some(ids)
        }
        _ => return None,
    };
    Some((room_slot_id, char_inst_ids))
}

/// 去掉首尾 ASCII 空白（空 body 与只有空白的 body 等价）。
fn trim_ascii(body: &[u8]) -> &[u8] {
    let mut start = 0;
    let mut end = body.len();
    while start < end && body[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && body[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    &body[start..end]
}

fn auth_uid(req: &Request<Incoming>) -> Option<String> {
    req.headers()
        .get("uid")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

fn auth_secret(req: &Request<Incoming>) -> Option<String> {
    req.headers()
        .get("secret")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

/// 投递到 uid 所属分片并等待响应（分片内同步执行；reactor 不阻塞其它连接）。
async fn send_to_shard<F>(state: &ServerState, uid: &str, make: F) -> Option<ShardResult>
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    if state.handle_for(uid).send(make(tx)).is_err() {
        return None;
    }
    rx.await.ok()
}

/// 把分片结果写成 HTTP 响应。
fn shard_response(result: Option<ShardResult>) -> Response<Full<Bytes>> {
    match result {
        Some(Ok(reply)) => json_encoded(reply.bytes, reply.gzip),
        Some(Err(err)) => json_status(
            StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            err.body.to_vec(),
        ),
        None => service_unavailable(),
    }
}

fn service_unavailable() -> Response<Full<Bytes>> {
    json_status(
        StatusCode::SERVICE_UNAVAILABLE,
        r#"{"status":503,"msg":"shard unavailable"}"#
            .to_string()
            .into_bytes(),
    )
}

fn unauthorized() -> Response<Full<Bytes>> {
    json_status(
        StatusCode::UNAUTHORIZED,
        r#"{"status":401,"msg":"未登录（缺少 secret）"}"#
            .to_string()
            .into_bytes(),
    )
}

/// 把分片结果写成 202 Accepted（building 批量端点对齐参考实现的 202）。
fn shard_accepted(result: Option<ShardResult>) -> Response<Full<Bytes>> {
    match result {
        Some(Ok(reply)) => json_encoded_status(StatusCode::ACCEPTED, reply.bytes, reply.gzip),
        Some(Err(err)) => json_status(
            StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            err.body.to_vec(),
        ),
        None => service_unavailable(),
    }
}

/// 按需 gzip 的 JSON 响应（客户端按魔数嗅探解压）。
fn json_encoded(body: Bytes, gzip: bool) -> Response<Full<Bytes>> {
    json_encoded_status(StatusCode::OK, body, gzip)
}

/// 指定状态码的按需 gzip JSON 响应。
fn json_encoded_status(status: StatusCode, body: Bytes, gzip: bool) -> Response<Full<Bytes>> {
    let mut builder = Response::builder()
        .status(status)
        .header(hyper::header::CONTENT_TYPE, "application/json; charset=utf-8");
    if gzip {
        builder = builder.header(hyper::header::CONTENT_ENCODING, "gzip");
    }
    builder.body(Full::new(body)).expect("valid response")
}

async fn read_body(req: Request<Incoming>) -> Bytes {
    match req.into_body().collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => Bytes::new(),
    }
}

fn json_ok(body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::OK)
        .header(hyper::header::CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Full::new(Bytes::from(body)))
        .expect("valid response")
}

fn json_status(status: StatusCode, body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(hyper::header::CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Full::new(Bytes::from(body)))
        .expect("valid response")
}

/// 复刻 Express 默认 404（旧实现行为：未匹配方法与路径返回 HTML）。
fn not_found(method: &Method, path: &str) -> Response<Full<Bytes>> {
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
