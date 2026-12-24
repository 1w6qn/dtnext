mod capture;

use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use dtnext_ops::backup::{BackupAction, BackupError, BackupOperation};
use dtnext_ops::gold::{GoldEdit, GoldError};
use dtnext_ops::mail::{MailDraft, MailError, MailOperation};
use dtnext_ops::read_timing;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::Incoming;
use hyper::header::{CONTENT_TYPE, HeaderMap, HeaderValue, SET_COOKIE};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use crate::ManageContext;
use crate::auth;
use crate::backend::{Backend, BackendError, ControlError, SaveImportError, SaveImportMode};
use crate::session::{Role, Session};
use crate::token::rand_hex;

const TICKET_TTL: Duration = Duration::from_secs(60);
const BACKEND_TIMEOUT: Duration = Duration::from_secs(2);
const PARTITION_LIMIT: usize = 256 * 1024;
const SAVE_BODY_LIMIT: usize = 8 * 1024 * 1024;
const PREVIEW_CHARS: usize = 2_000;
const DEFAULT_PLAYER_LIMIT: usize = 50;
const MAX_PLAYER_LIMIT: usize = 200;
const COOKIE_NAME: &str = "dn_admin";
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
                   connect-src 'self'; frame-ancestors 'none'; base-uri 'none'";

struct State<B: Backend> {
    ctx: ManageContext<B>,
    tickets: Mutex<HashMap<String, Instant>>,
    gold_grants: Mutex<HashMap<String, GoldGrant>>,
    lua_console_ports: Option<(u16, u16)>,
    local_listener: bool,
}

pub async fn serve<B: Backend + 'static>(
    addr: String,
    ctx: ManageContext<B>,
    shutdown: tokio::sync::oneshot::Receiver<()>,
) -> std::io::Result<()> {
    let listener = TcpListener::bind(&addr).await?;
    tracing::info!(addr = %addr, readonly = ctx.cfg.readonly, "admin plane listening");
    let address = listener.local_addr()?;
    let lua_console_ports = ctx
        .lua_console_game_port
        .filter(|_| !ctx.cfg.readonly && address.ip() == std::net::Ipv4Addr::LOCALHOST)
        .map(|port| (port, address.port()));
    let state = Arc::new(State {
        ctx,
        tickets: Mutex::new(HashMap::new()),
        gold_grants: Mutex::new(HashMap::new()),
        lua_console_ports,
        local_listener: address.ip().is_loopback(),
    });
    // Backend 的异步方法不保证 Send，连接任务须留在管理面线程。
    let local = tokio::task::LocalSet::new();
    local
        .run_until(async move {
            tokio::select! {
                res = accept_loop(listener, state) => res,
                _ = shutdown => {
                    tracing::info!("admin plane shutting down");
                    Ok(())
                }
            }
        })
        .await
}

async fn accept_loop<B: Backend + 'static>(
    listener: TcpListener,
    state: Arc<State<B>>,
) -> std::io::Result<()> {
    loop {
        let (stream, peer) = listener.accept().await?;
        let io = TokioIo::new(stream);
        let state = Arc::clone(&state);
        tokio::task::spawn_local(async move {
            let service = service_fn(move |req| {
                let state = Arc::clone(&state);
                async move { dispatch(req, state).await }
            });
            if let Err(err) = hyper::server::conn::http1::Builder::new()
                .keep_alive(true)
                .serve_connection(io, service)
                .await
            {
                tracing::debug!(%peer, error = %err, "admin connection closed");
            }
        });
    }
}

async fn dispatch<B: Backend>(
    req: Request<Incoming>,
    state: Arc<State<B>>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let started = Instant::now();
    let (parts, incoming) = req.into_parts();
    let path = parts.uri.path();
    let rid = rand_hex::<8>();
    let resp = match route(
        &parts.method,
        &parts.uri,
        parts.headers,
        incoming,
        &state,
        &rid,
    )
    .await
    {
        Ok(resp) => resp,
        Err(err) => err.into_response(&rid),
    };
    // 静态资源允许短缓存，API 一律 no-store（管理面数据不可缓存）。
    let cache = if path.starts_with("/console/static/") {
        "public, max-age=60"
    } else {
        "no-store"
    };
    let resp = with_security(resp, cache);
    tracing::debug!(
        method = %parts.method,
        path = %path,
        status = resp.status().as_u16(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "admin request"
    );
    Ok(resp)
}

async fn route<B: Backend>(
    method: &Method,
    uri: &hyper::Uri,
    headers: HeaderMap,
    incoming: Incoming,
    state: &State<B>,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    // 带 Origin 的请求必须先过来源校验（跨站写/读一律拒绝）。
    if !auth::origin_allowed(&headers, &state.ctx.cfg.allowed_origins) {
        return Err(ApiError::forbidden_origin());
    }

    let path = uri.path();
    let query = uri.query().unwrap_or("");

    // 内置控制台：静态资源本身不鉴权（脚本自行处理 401）。
    if path == "/console" || path.starts_with("/console/") {
        return console(&state.ctx, method, path);
    }

    let Some(rest) = path.strip_prefix("/admin/v1") else {
        return Err(ApiError::not_found("接口不存在"));
    };
    let segs: Vec<String> = rest
        .split('/')
        .filter(|s| !s.is_empty())
        .map(pct_decode)
        .collect();
    let is_read = method == Method::GET || method == Method::HEAD;

    match segs.as_slice() {
        [players, uid, action] if players == "players" && action == "import-save" => {
            only_post(method)?;
            require_write(state, &headers)?;
            let mode = match query_param(query, "mode").as_deref() {
                Some("preview") => SaveImportMode::Preview,
                Some("create") => SaveImportMode::Create,
                Some("replace") => match query_param(query, "guard") {
                    Some(guard) => SaveImportMode::guarded_replace(&guard)
                        .ok_or_else(|| ApiError::invalid_param("存档预览凭据无效"))?,
                    None => SaveImportMode::Replace,
                },
                _ => {
                    return Err(ApiError::invalid_param(
                        "mode 必须为 preview、create 或 replace",
                    ));
                }
            };
            check_declared_len(&headers, SAVE_BODY_LIMIT)?;
            let body = read_body(incoming, SAVE_BODY_LIMIT).await?;
            return import_save(state, uid, body, mode, rid).await;
        }
        [players, uid, action, key] if players == "players" && action == "save" => {
            use dtnext_ops::save_edit::EditError;
            let edit = if is_read {
                require_read(state, &headers)?;
                None
            } else {
                only_post(method)?;
                require_write(state, &headers)?;
                check_declared_len(&headers, SAVE_BODY_LIMIT)?;
                let body = read_body(incoming, SAVE_BODY_LIMIT).await?;
                Some(parse_input(
                    &body,
                    "存档编辑需要分区内容、原版本和提交标记",
                )?)
            };
            let result = state
                .ctx
                .backend
                .edit_save(uid, state.ctx.clock.server_time_seconds(), key, edit, rid)
                .await
                .map_err(ApiError::delivery)?
                .map_err(|err| match err {
                    EditError::Invalid(message) => ApiError::invalid_param(message),
                    EditError::Missing => ApiError::not_found("玩家或存档分区不存在"),
                    EditError::Conflict => ApiError::new(
                        StatusCode::CONFLICT,
                        "ADMIN_SAVE_CONFLICT",
                        "存档分区已变更，请重新读取后再编辑",
                    ),
                    EditError::Storage => ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "ADMIN_SAVE_UNAVAILABLE",
                        "存档暂不可用，请重新读取并核对分区内容",
                    ),
                })?;
            return Ok(json_ok(rid, result));
        }
        _ => {}
    }

    let body = if is_read {
        Bytes::new()
    } else {
        check_declared_len(&headers, state.ctx.cfg.max_body_bytes)?;
        read_body(incoming, state.ctx.cfg.max_body_bytes).await?
    };

    if segs.first().is_some_and(|segment| segment == "stronghold") {
        return stronghold(state, &headers, method, &segs[1..], query, &body, rid).await;
    }

    match segs.as_slice() {
        [resource, path @ ..] if resource == "capture" => {
            capture::route(state, &headers, method, path, query, &body, rid).await
        }
        [one] => match one.as_str() {
            "health" => {
                only_get(method)?;
                health(state, &headers, rid).await
            }
            "overview" | "metrics" | "shards" => {
                only_get(method)?;
                require_read(state, &headers)?;
                let stats = backend_call(state.ctx.backend.shard_stats()).await?;
                if one == "shards" {
                    return Ok(json_ok(rid, json!({ "shards": stats })));
                }
                let players: usize = stats.iter().map(|s| s.players).sum();
                let mut data = json!({
                    "uptimeSec": state.ctx.uptime_secs(),
                    "shardCount": stats.len(),
                    "players": players,
                    "shards": stats,
                });
                if one == "overview" {
                    data["version"] = json!(state.ctx.version);
                    data["storeDegraded"] = json!(stats.iter().any(|s| !s.store_ok));
                    data["readonly"] = json!(state.ctx.cfg.readonly);
                    data["sessions"] = json!(state.ctx.sessions.len());
                    data["resources"] = json!(state.ctx.runtime_resources);
                    data["apRegeneration"] = json!(state.ctx.runtime_ap_regeneration);
                }
                Ok(json_ok(rid, data))
            }
            "players" => {
                only_get(method)?;
                players(state, &headers, query, rid).await
            }
            "config" => {
                only_get(method)?;
                config(state, &headers, rid).await
            }
            _ => Err(ApiError::not_found("接口不存在")),
        },
        [a, b] => match (a.as_str(), b.as_str()) {
            ("catalog", module) => {
                only_get(method)?;
                catalog(state, &headers, module, query, rid)
            }
            ("shards", id) => {
                only_get(method)?;
                shard_detail(state, &headers, id, rid).await
            }
            ("players", uid) => {
                only_get(method)?;
                player_detail(state, &headers, uid, rid).await
            }
            ("session", "ticket") => {
                only_post(method)?;
                session_ticket(state, &headers, &body, rid).await
            }
            ("session", "login") => {
                only_post(method)?;
                session_login(state, &body, rid).await
            }
            ("session", "logout") => {
                only_post(method)?;
                session_logout(state, &headers, rid).await
            }
            _ => Err(ApiError::not_found("接口不存在")),
        },
        [a, uid, collection] if a == "players" && collection == "friends" => {
            only_get(method)?;
            require_read(state, &headers)?;
            if !state.local_listener {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "ADMIN_FRIENDS_LOCAL_ONLY",
                    "仅本机管理端可查看好友",
                ));
            }
            let friends = backend_call(state.ctx.backend.friend_list(uid))
                .await?
                .ok_or_else(|| ApiError::not_found("本机存档尚无此玩家"))?;
            Ok(json_ok(rid, friends))
        }
        [a, uid, action] if a == "players" && action == "lua-console-grant" => {
            only_post(method)?;
            require_write(state, &headers)?;
            issue_gold_grant(state, uid, rid).await
        }
        [a, uid, action] if a == "players" && action == "lua-console-gold" => {
            only_post(method)?;
            use_gold_grant(state, &headers, uid, &body, rid).await
        }
        [a, uid, backups] if a == "players" && backups == "backups" => {
            let operation = if is_read {
                require_read(state, &headers)?;
                BackupOperation::List
            } else {
                only_post(method)?;
                require_write(state, &headers)?;
                let action: BackupAction = parse_input(&body, "备份操作请求无效")?;
                BackupOperation::Write(action)
            };
            operator_backup(state, uid, operation, rid).await
        }
        [a, b, c, d] => {
            match (a.as_str(), b.as_str(), c.as_str()) {
                ("players", uid, "mails") if d == "inbox" => {
                    only_get(method)?;
                    require_read(state, &headers)?;
                    let offset = query_param(query, "offset").map_or(Ok(0), |value| {
                        value
                            .parse::<usize>()
                            .map_err(|_| ApiError::invalid_param("offset 必须是非负整数"))
                    })?;
                    operator_mail(state, uid, MailOperation::List { offset }, rid).await
                }
                ("players", uid, "mails") if d == "templates" => {
                    only_get(method)?;
                    require_read(state, &headers)?;
                    operator_mail(state, uid, MailOperation::Templates, rid).await
                }
                ("players", uid, "mails") if d == "revoke" => {
                    only_post(method)?;
                    require_write(state, &headers)?;
                    let request: OperatorMailTarget = parse_input(&body, "邮件请求 JSON 无效")?;
                    operator_mail(state, uid, MailOperation::Revoke { id: request.id }, rid).await
                }
                ("players", uid, "mails")
                    if matches!(d.as_str(), "preview" | "send" | "update") =>
                {
                    only_post(method)?;
                    require_write(state, &headers)?;
                    let request: OperatorMailBody = parse_input(&body, "邮件请求 JSON 无效")?;
                    let operation = match (d.as_str(), request.id, request.key, request.digest) {
                        ("preview", None, None, None) => MailOperation::Preview(request.draft),
                        ("send", None, Some(key), Some(digest)) => MailOperation::Send {
                            draft: request.draft,
                            key,
                            digest,
                        },
                        ("update", Some(id), Some(key), Some(digest)) => MailOperation::Update {
                            id,
                            draft: request.draft,
                            key,
                            digest,
                        },
                        _ => return Err(ApiError::invalid_param("发送需要预览摘要与幂等键")),
                    };
                    operator_mail(state, uid, operation, rid).await
                }
                ("players", uid, "replays") => {
                    only_get(method)?;
                    require_read(state, &headers)?;
                    let (stage, record) = d
                        .split_once('~')
                        .map_or((d.as_str(), None), |(s, id)| (s, Some(id)));
                    if stage.len() > 120
                        || stage.is_empty()
                        || !stage
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'#'))
                        || record.is_some_and(|id| {
                            id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                    {
                        return Err(ApiError::invalid_param("关卡编号无效"));
                    }
                    let replay = backend_call(state.ctx.backend.read_replay(uid, d))
                        .await?
                        .ok_or_else(|| ApiError::not_found("此关卡没有保存作战录像"))?;
                    Ok(json_ok(
                        rid,
                        json!({ "stageId": stage, "recordId": record, "battleReplay": replay }),
                    ))
                }
                ("players", uid, "friends") if d == "edit" => {
                    only_post(method)?;
                    require_write(state, &headers)?;
                    if !state.local_listener {
                        return Err(ApiError::new(
                            StatusCode::FORBIDDEN,
                            "ADMIN_FRIENDS_LOCAL_ONLY",
                            "仅本机管理端可编辑好友",
                        ));
                    }
                    let operation: serde_json::Value = parse_input(&body, "好友操作 JSON 无效")?;
                    state
                        .ctx
                        .backend
                        .friend_edit(uid, state.ctx.clock, &operation)
                        .await
                        .map_err(ApiError::delivery)?
                        .map_err(ApiError::invalid_param)?;
                    Ok(json_ok(rid, json!({"saved": true})))
                }
                ("players", uid, "progress") if d == "earned" => {
                    use dtnext_ops::earned_progress::Error;
                    let (caller, input) = if method == Method::GET {
                        (require_read(state, &headers)?, None)
                    } else {
                        only_post(method)?;
                        let caller = require_write(state, &headers)?;
                        let claim = parse_input(&body, "需要提交预览返回的存档版本")?;
                        (caller, Some(claim))
                    };
                    if !state.local_listener || !caller.is_operator() {
                        return Err(ApiError::new(
                            StatusCode::FORBIDDEN,
                            "ADMIN_EARNED_LOCAL_ONLY",
                            "仅本机管理员可结算已达成进度",
                        ));
                    }
                    let result = state
                        .ctx
                        .backend
                        .earned_progress(uid, state.ctx.clock.server_time_seconds(), input)
                        .await
                        .map_err(ApiError::delivery)?
                        .map_err(|err| match err {
                            Error::Missing => ApiError::not_found("当前本机玩家不存在"),
                            Error::Conflict => ApiError::new(
                                StatusCode::CONFLICT,
                                "ADMIN_EARNED_STALE",
                                "存档已更新，请重新预览",
                            ),
                            Error::Unavailable => ApiError::new(
                                StatusCode::SERVICE_UNAVAILABLE,
                                "ADMIN_EARNED_UNAVAILABLE",
                                "未能确认结算，请先读取存档结果，不要重复提交",
                            ),
                        })?;
                    Ok(json_ok(rid, result))
                }
                ("players", uid, "squads") => {
                    use dtnext_ops::squad::EditError;
                    only_post(method)?;
                    let caller = require_write(state, &headers)?;
                    if !caller.is_operator() {
                        return Err(ApiError::new(
                            StatusCode::FORBIDDEN,
                            "ADMIN_SQUAD_OPERATOR_ONLY",
                            "仅管理员可编辑编队",
                        ));
                    }
                    if !state.local_listener {
                        return Err(ApiError::new(
                            StatusCode::FORBIDDEN,
                            "ADMIN_SQUAD_LOCAL_ONLY",
                            "仅本机管理端可编辑编队",
                        ));
                    }
                    let squad_id = d
                        .parse::<i32>()
                        .ok()
                        .filter(|id| *id >= 0)
                        .ok_or_else(|| ApiError::invalid_param("编队编号无效"))?;
                    let edit = parse_input(&body, "slots 必须由空槽或干员实例编号组成")?;
                    let result = state
                        .ctx
                        .backend
                        .edit_squad(
                            uid,
                            state.ctx.clock.server_time_seconds(),
                            i64::from(squad_id),
                            edit,
                        )
                        .await
                        .map_err(ApiError::delivery)?
                        .map_err(|err| match err {
                            EditError::Missing => ApiError::not_found("玩家或编队不存在"),
                            EditError::Conflict => ApiError::new(
                                StatusCode::CONFLICT,
                                "ADMIN_SQUAD_STALE",
                                "编队已变更，请重新加载后再编辑",
                            ),
                            EditError::Invalid => {
                                ApiError::invalid_param("编队槽位无效，或包含重复、未拥有的干员")
                            }
                            EditError::Unavailable => ApiError::new(
                                StatusCode::SERVICE_UNAVAILABLE,
                                "ADMIN_SQUAD_UNAVAILABLE",
                                "未能保存编队，请重新加载后核对",
                            ),
                        })?;
                    Ok(json_ok(rid, result))
                }
                ("players", uid, "stronghold") if d == "save" => {
                    use dtnext_ops::stronghold::SaveError;
                    let edit = if method == Method::GET {
                        require_read(state, &headers)?;
                        if !state.local_listener {
                            return Err(ApiError::new(
                                StatusCode::FORBIDDEN,
                                "ADMIN_STRONGHOLD_LOCAL_ONLY",
                                "仅本机管理端可查看卫戍协议存档",
                            ));
                        }
                        None
                    } else {
                        only_post(method)?;
                        let caller = require_write(state, &headers)?;
                        if !state.local_listener || !caller.is_operator() {
                            return Err(ApiError::new(
                                StatusCode::FORBIDDEN,
                                "ADMIN_STRONGHOLD_LOCAL_ONLY",
                                "仅本机管理端的管理员可调整卫戍协议存档",
                            ));
                        }
                        Some(parse_input(&body, "无效的卫戍协议存档操作")?)
                    };
                    let result = state
                        .ctx
                        .backend
                        .stronghold_save(
                            uid,
                            state.ctx.clock.server_time_seconds(),
                            state.ctx.clock.phase_time_seconds(),
                            edit,
                            rid,
                        )
                        .await
                        .map_err(ApiError::delivery)?
                        .map_err(|error| match error {
                            SaveError::Missing => ApiError::not_found("未找到玩家存档"),
                            SaveError::Invalid => ApiError::invalid_param("字段或数值不受支持"),
                            SaveError::Rejected(reason) => ApiError::invalid_param(reason),
                            SaveError::Busy => ApiError::new(
                                StatusCode::CONFLICT,
                                "ADMIN_STRONGHOLD_BUSY",
                                "请结束现有模拟、结算或协作房间后再修改",
                            ),
                            SaveError::Stale => ApiError::new(
                                StatusCode::CONFLICT,
                                "ADMIN_STRONGHOLD_STALE",
                                "赛季、字段或原值已变化，请刷新后再试",
                            ),
                            SaveError::Unavailable => ApiError::new(
                                StatusCode::SERVICE_UNAVAILABLE,
                                "ADMIN_STRONGHOLD_UNAVAILABLE",
                                "卫戍协议存档暂不可用",
                            ),
                        })?;
                    Ok(json_ok(rid, result))
                }
                ("players", uid, "building") if d == "rooms" => {
                    use dtnext_ops::building_room::EditError;
                    only_post(method)?;
                    let caller = require_write(state, &headers)?;
                    if !state.local_listener || !caller.is_operator() {
                        return Err(ApiError::new(
                            StatusCode::FORBIDDEN,
                            "ADMIN_ROOM_LOCAL_ONLY",
                            "仅本机管理端的管理员可调整基建",
                        ));
                    }
                    let edit = parse_input(&body, "基建操作或房间状态无效")?;
                    let result = state.ctx.backend.edit_building_room(
                    uid, state.ctx.clock.server_time_seconds(), edit,
                ).await.map_err(ApiError::delivery)?.map_err(|error| match error {
                    EditError::Missing => ApiError::not_found("玩家尚未建立基建"),
                    EditError::Invalid => ApiError::invalid_param("当前房间不支持此操作"),
                    EditError::Conflict => ApiError::new(StatusCode::CONFLICT, "ADMIN_ROOM_STALE",
                        "房间已变更，请刷新后再试"),
                    EditError::Rejected => ApiError::new(StatusCode::CONFLICT, "ADMIN_ROOM_REJECTED",
                        "操作未生效，请核对施工时间、前置条件、建材、电力、进驻和待收取产物"),
                    EditError::Unavailable => ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "ADMIN_ROOM_UNAVAILABLE",
                        "基建服务暂不可用，请刷新核对"),
                })?;
                    Ok(json_ok(rid, result))
                }
                ("players", uid, "building") if d == "fast-forward" => {
                    only_post(method)?;
                    require_write(state, &headers)?;
                    let edit = parse_input(&body, "基建快进需要 deltaTime（整数秒）")?;
                    building_fast_forward(state, uid, edit, rid).await
                }
                ("players", uid, "partitions") => {
                    only_get(method)?;
                    partition(state, &headers, uid, d, rid).await
                }
                _ => Err(ApiError::not_found("接口不存在")),
            }
        }
        _ => Err(ApiError::not_found("接口不存在")),
    }
}

const GOLD_GRANT_TTL: Duration = Duration::from_secs(300);

struct GoldGrant {
    uid: String,
    expires: Instant,
    prepared: Option<(i64, i64)>,
}

async fn issue_gold_grant<B: Backend>(
    state: &State<B>,
    uid: &str,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let (game_port, manage_port) = state
        .lua_console_ports
        .ok_or_else(|| ApiError::not_found("本机 Lua 控制台写入未启用"))?;
    if uid.is_empty() || uid.chars().count() > 64 || uid.chars().any(char::is_control) {
        return Err(ApiError::invalid_param("UID 无效"));
    }
    if backend_call(state.ctx.backend.player_meta(uid))
        .await?
        .is_none()
    {
        return Err(ApiError::not_found("目标玩家不存在"));
    }
    let token = rand_hex::<16>();
    let now = Instant::now();
    let mut grants = state.gold_grants.lock().expect("gold grant table poisoned");
    grants.retain(|_, grant| grant.expires > now);
    if grants.len() >= 64 {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "ADMIN_GRANT_LIMIT",
            "请等待旧授权码过期",
        ));
    }
    grants.insert(
        token.clone(),
        GoldGrant {
            uid: uid.to_owned(),
            expires: now + GOLD_GRANT_TTL,
            prepared: None,
        },
    );
    tracing::info!(uid, request_id = rid, "issued scoped console gold grant");
    Ok(json_ok(
        rid,
        json!({"grantToken": format!("{game_port}.{manage_port}.{token}"), "expiresIn": 300}),
    ))
}

async fn use_gold_grant<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    uid: &str,
    body: &Bytes,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    if state.lua_console_ports.is_none() {
        return Err(ApiError::not_found("本机 Lua 控制台写入未启用"));
    }
    let token = auth::bearer(headers)
        .filter(|value| value.len() == 32)
        .ok_or_else(ApiError::unauthorized)?;
    let edit: GoldEdit = parse_input(body, "龙门币请求无效")?;
    {
        let now = Instant::now();
        let mut grants = state.gold_grants.lock().expect("gold grant table poisoned");
        grants.retain(|_, grant| grant.expires > now);
        let grant = grants
            .get(&token)
            .filter(|grant| grant.uid == uid)
            .ok_or_else(ApiError::unauthorized)?;
        if let Some(expected) = edit.expected {
            if grant.prepared != Some((expected, edit.gold)) {
                return Err(ApiError::invalid_param("请先预览相同的余额变更"));
            }
            grants.remove(&token);
        }
    }
    let preview = edit.expected.is_none();
    let new_gold = edit.gold;
    let result = state
        .ctx
        .backend
        .operator_gold(uid, edit, rid)
        .await
        .map_err(ApiError::delivery)?
        .map_err(|error| match error {
            GoldError::Invalid => ApiError::invalid_param("无效的余额或玩家存档"),
            GoldError::Missing => ApiError::not_found("目标玩家不存在"),
            GoldError::Conflict => ApiError::new(
                StatusCode::CONFLICT,
                "ADMIN_GOLD_CONFLICT",
                "当前余额已变更，请重新授权并预览",
            ),
            GoldError::Storage => ApiError::shard_unavailable(),
        })?;
    if preview {
        let before = result["before"]
            .as_i64()
            .ok_or_else(ApiError::shard_unavailable)?;
        let mut grants = state.gold_grants.lock().expect("gold grant table poisoned");
        let grant = grants
            .get_mut(&token)
            .filter(|grant| grant.expires > Instant::now())
            .ok_or_else(ApiError::unauthorized)?;
        grant.prepared = Some((before, new_gold));
    }
    Ok(json_ok(rid, result))
}

#[allow(clippy::too_many_arguments)]
async fn stronghold<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    method: &Method,
    path: &[String],
    query: &str,
    body: &Bytes,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    use dtnext_ops::stronghold::{Close, Command, Error, MAX_ROOMS, valid_key};
    let command = match path {
        [rooms] if rooms == "rooms" => {
            only_get(method)?;
            require_read(state, headers)?;
            let limit = query_param(query, "limit")
                .map(|s| s.parse::<usize>())
                .transpose()
                .map_err(|_| ApiError::invalid_param("invalid room limit"))?
                .unwrap_or(20);
            let after = query_param(query, "after");
            if !(1..=MAX_ROOMS).contains(&limit)
                || after.as_deref().is_some_and(|key| !valid_key(key))
            {
                return Err(ApiError::invalid_param("invalid room cursor or limit"));
            }
            Command::List { after, limit }
        }
        [category, id] if category == "rooms" || category == "players" => {
            only_get(method)?;
            require_read(state, headers)?;
            if !valid_key(id) {
                return Err(ApiError::invalid_param("invalid room ID or UID"));
            }
            if category == "rooms" {
                Command::Room(id.clone())
            } else {
                Command::Player(id.clone())
            }
        }
        [rooms, id, close] if rooms == "rooms" && close == "close" => {
            only_post(method)?;
            require_write(state, headers)?;
            let edit: Close = parse_input(body, "invalid close request")?;
            if !valid_key(id) || !edit.valid() {
                return Err(ApiError::invalid_param("invalid room ID or close reason"));
            }
            Command::Close {
                id: id.clone(),
                edit,
                request_id: rid.to_owned(),
            }
        }
        _ => return Err(ApiError::not_found("unknown Stronghold admin endpoint")),
    };
    let phase_now = state.ctx.clock.phase_time_seconds();
    let value = state
        .ctx
        .backend
        .stronghold_admin(phase_now, command)
        .await
        .map_err(ApiError::delivery)?
        .map_err(|error| match error {
            Error::Missing => ApiError::not_found("Stronghold room not found"),
            Error::StaleRevision => ApiError::new(
                StatusCode::CONFLICT,
                "ADMIN_STRONGHOLD_STALE_REVISION",
                "room changed; inspect it again",
            ),
            Error::Active => ApiError::new(
                StatusCode::CONFLICT,
                "ADMIN_STRONGHOLD_ACTIVE",
                "room is beyond matchmaking; explicit active-room confirmation is required",
            ),
            Error::Invalid => ApiError::invalid_param("invalid Stronghold admin request"),
            Error::Unavailable => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_STRONGHOLD_UNAVAILABLE",
                "room store unavailable or result uncertain; inspect before retry",
            ),
        })?;
    Ok(json_ok(rid, value))
}

async fn building_fast_forward<B: Backend>(
    state: &State<B>,
    uid: &str,
    edit: dtnext_ops::building::FastForward,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    use dtnext_ops::building::FastForwardError;
    let result = state
        .ctx
        .backend
        .building_fast_forward(uid, state.ctx.clock.server_time_seconds(), edit)
        .await
        .map_err(ApiError::delivery)?
        .map_err(|err| match err {
            FastForwardError::Invalid => ApiError::invalid_param(
                "deltaTime 必须为 1–86400 整数秒，expectedSerial 必须为非负整数",
            ),
            FastForwardError::Missing => ApiError::not_found("目标玩家或基建存档不存在"),
            FastForwardError::Conflict => ApiError::new(
                StatusCode::CONFLICT,
                "ADMIN_BUILDING_FAST_FORWARD_CONFLICT",
                "快进序号或基建时钟已变化；请核对是否已提交，不要直接重发",
            ),
            FastForwardError::Unavailable => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_BUILDING_FAST_FORWARD_UNAVAILABLE",
                "快进未确认；用原序号重试不会重复快进",
            ),
        })?;
    Ok(json_ok(rid, result))
}

async fn operator_backup<B: Backend>(
    state: &State<B>,
    uid: &str,
    operation: BackupOperation,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let result = state
        .ctx
        .backend
        .operator_backup(uid, state.ctx.clock.server_time_seconds(), operation, rid)
        .await
        .map_err(ApiError::delivery)?
        .map_err(|err| match err {
            BackupError::Invalid(message) => ApiError::invalid_param(message),
            BackupError::Missing(message) => ApiError::not_found(message),
            BackupError::Conflict(message) => {
                ApiError::new(StatusCode::CONFLICT, "ADMIN_BACKUP_CONFLICT", message)
            }
            BackupError::Storage => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_BACKUP_UNAVAILABLE",
                "存档备份暂不可用；请刷新列表和存档状态",
            ),
        })?;
    Ok(json_ok(rid, result))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OperatorMailBody {
    id: Option<i64>,
    draft: MailDraft,
    key: Option<String>,
    digest: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OperatorMailTarget {
    id: i64,
}

async fn operator_mail<B: Backend>(
    state: &State<B>,
    uid: &str,
    operation: MailOperation,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let result = state
        .ctx
        .backend
        .operator_mail(uid, state.ctx.clock.server_time_seconds(), operation, rid)
        .await
        .map_err(ApiError::delivery)?
        .map_err(|err| match err {
            MailError::Invalid(message) => ApiError::invalid_param(message),
            MailError::MissingPlayer => ApiError::not_found("目标玩家不存在"),
            MailError::Conflict(message) => {
                ApiError::new(StatusCode::CONFLICT, "ADMIN_MAIL_CONFLICT", message)
            }
            MailError::Unavailable => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_MAIL_UNAVAILABLE",
                "邮箱暂不可用；发送失败时请用同一预览重试",
            ),
        })?;
    Ok(json_ok(rid, result))
}

async fn import_save<B: Backend>(
    state: &State<B>,
    uid: &str,
    body: Bytes,
    mode: SaveImportMode,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let imported = state
        .ctx
        .backend
        .import_save(uid, body, mode)
        .await
        .map_err(|err| match err {
            SaveImportError::Invalid(message) => ApiError::invalid_param(message),
            SaveImportError::Conflict(message) => {
                ApiError::new(StatusCode::CONFLICT, "ADMIN_SAVE_CONFLICT", message)
            }
            SaveImportError::OutcomeUnknown => {
                tracing::error!(uid, "admin import save outcome unknown");
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "ADMIN_SAVE_OUTCOME_UNKNOWN",
                    "存档导入结果未确认，请勿重复覆盖。请在分片恢复后核对存档",
                )
            }
            SaveImportError::Unavailable(err) => {
                tracing::warn!(uid, error = %err, "admin import save failed");
                ApiError::shard_unavailable()
            }
        })?;
    Ok(json_ok(
        rid,
        json!({
            "uid": uid,
            "sourceUid": imported.source_uid,
            "nickname": imported.nickname,
            "level": imported.level,
            "existed": imported.existed,
            "origin": imported.origin,
            "guard": imported.guard,
            "preview": imported.preview,
            "applied": mode != SaveImportMode::Preview,
        }),
    ))
}

async fn health<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    // health_public 时免鉴权（供启动器/探活使用）。
    if !state.ctx.cfg.health_public && authenticate(state, headers).is_none() {
        return Err(ApiError::unauthorized());
    }
    let shards = state.ctx.backend.shard_count();
    Ok(json_ok(
        rid,
        json!({
            "status": "ok",
            "version": state.ctx.version,
            "uptimeSec": state.ctx.uptime_secs(),
            "shards": shards,
            "readonly": state.ctx.cfg.readonly,
        }),
    ))
}

async fn shard_detail<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    id: &str,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    require_read(state, headers)?;
    let Ok(id) = id.parse::<usize>() else {
        return Err(ApiError::invalid_param("分片 id 必须是数字"));
    };
    let Some(stat) = backend_call(state.ctx.backend.shard_stat(id)).await? else {
        return Err(ApiError::not_found("分片不存在"));
    };
    Ok(json_ok(rid, json!(stat)))
}

async fn players<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    query: &str,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    require_read(state, headers)?;
    let limit = player_limit(query)?;
    let q = query_param(query, "q").unwrap_or_default();
    let page = backend_call(state.ctx.backend.list_players(&q, limit)).await?;
    let total = page.total;
    let truncated = total > page.entries.len();
    Ok(json_ok(
        rid,
        json!({ "items": page.entries, "truncated": truncated, "total": total }),
    ))
}

async fn player_detail<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    uid: &str,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    require_read(state, headers)?;
    let meta = backend_call(state.ctx.backend.player_meta(uid)).await?;
    let Some(meta) = meta else {
        return Err(ApiError::not_found("玩家不存在"));
    };
    Ok(json_ok(rid, json!(meta)))
}

const SAVE_TRACE_HEADER: &str = "x-dtnext-save-trace";

fn save_trace_id<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    // Do not let caller-supplied keys or arbitrary header text enter diagnostics.
    if !matches!(
        key,
        "status"
            | "troop"
            | "inventory"
            | "shop"
            | "buildingOverview"
            | "rlv2Overview"
            | "replayIndex"
            | "gachaHistory"
            | "journeyOverview"
    ) {
        return None;
    }
    let headers_for_trace = headers.get_all(SAVE_TRACE_HEADER);
    let mut values = headers_for_trace.iter();
    let id = values.next()?.to_str().ok()?;
    (values.next().is_none()
        && id.len() == 16
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')))
    .then_some(id)
}

async fn partition<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    uid: &str,
    key: &str,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let caller = require_read(state, headers)?;
    let trace = (state.local_listener && caller.bearer)
        .then(|| save_trace_id(headers, key))
        .flatten();
    let call = backend_call(state.ctx.backend.read_partition(
        uid,
        key,
        state.ctx.clock.server_time_seconds(),
        trace,
    ))
    .await;
    if let Some(id) = trace.filter(|_| call.is_err()) {
        tracing::debug!(trace_id = %id, partition = key, "desktop save reply unavailable");
    }
    let mut read = call?;
    let Some(bytes) = read.bytes else {
        return Err(ApiError::not_found("分区不存在"));
    };
    let raw_len = bytes.len();
    if raw_len > PARTITION_LIMIT {
        return Err(ApiError::too_large(
            "分区内容超过 256 KiB，请用导出工具查看",
        ));
    }
    let started = read.timing.as_ref().map(|_| Instant::now());
    let decoded = dtnext_json::from_slice::<Value>(&bytes);
    let json_us = started.map(|start| read_timing::micros(start.elapsed()));
    let mut data = match decoded {
        Ok(value) => json!({
            "uid": uid,
            "key": key,
            "json": value,
            "rawLen": raw_len,
        }),
        Err(_) => {
            // 非 JSON：给限长文本预览，避免把存档字节直接塞进页面。
            let text = String::from_utf8_lossy(&bytes);
            let preview: String = text.chars().take(PREVIEW_CHARS).collect();
            json!({
                "uid": uid,
                "key": key,
                "json": null,
                "textPreview": preview,
                "rawLen": raw_len,
            })
        }
    };
    if let Some(timing) = read
        .timing
        .as_mut()
        .filter(|timing| trace == Some(timing.id.as_str()))
    {
        timing.response_json_us = json_us;
        tracing::debug!(trace_id = %timing.id, partition = key, response_json_us = ?json_us,
            "desktop save response decoding");
        data["readTiming"] = json!(timing);
    }
    Ok(json_ok(rid, data))
}

fn catalog<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    module: &str,
    query: &str,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    require_read(state, headers)?;
    let rows = state
        .ctx
        .catalog
        .entries(module)
        .ok_or_else(|| ApiError::not_found("内容分类不存在"))?;
    let raw = query_param(query, "q").unwrap_or_default();
    if raw.chars().count() > 100 {
        return Err(ApiError::invalid_param("搜索词最多 100 字"));
    }
    let parse = |name, default| -> Result<usize, ApiError> {
        query_param(query, name).map_or(Ok(default), |value| {
            value
                .parse::<usize>()
                .map_err(|_| ApiError::invalid_param("limit 和 offset 必须是非负整数"))
        })
    };
    let limit = parse("limit", 40)?.clamp(1, 100);
    let offset = parse("offset", 0)?;
    let needle = raw.trim().to_lowercase();
    let matching = rows.iter().filter(|entry| {
        needle.is_empty()
            || [&entry.id, &entry.name, &entry.kind]
                .iter()
                .any(|value| value.to_lowercase().contains(&needle))
    });
    let total = matching.clone().count();
    let entries: Vec<_> = matching.skip(offset).take(limit).collect();
    let mut page = json!({
        "contentHash": state.ctx.catalog.content_hash,
        "serverTime": state.ctx.clock.server_time_seconds(),
        "total": total, "offset": offset, "limit": limit, "entries": entries,
    });
    if module == "pools" {
        page["imageIndex"] = json!(state.ctx.catalog.pool_image_index);
    }
    Ok(json_ok(rid, page))
}

async fn config<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    require_read(state, headers)?;
    // 脱敏：token 与任何路径都不出现。
    Ok(json_ok(
        rid,
        json!({
            "readonly": state.ctx.cfg.readonly,
            "luaConsoleWrite": state.lua_console_ports.is_some(),
            "enableConsole": state.ctx.cfg.enable_console,
            "sessionTtlSec": state.ctx.cfg.session_ttl_sec,
            "listen": state.ctx.cfg.listen,
            "healthPublic": state.ctx.cfg.health_public,
        }),
    ))
}

async fn session_ticket<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    body: &Bytes,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let token = auth::bearer(headers).or_else(|| json_field(body, "token"));
    let Some(token) = token else {
        return Err(ApiError::invalid_param("缺少 token 字段"));
    };
    if !state.ctx.token.verify(&token) {
        tracing::warn!(
            fingerprint = %state.ctx.token.fingerprint(),
            "admin auth failed: ticket token mismatch"
        );
        return Err(ApiError::unauthorized());
    }
    let ticket = rand_hex::<24>();
    {
        let now = Instant::now();
        let mut tickets = state.tickets.lock().expect("ticket table poisoned");
        tickets.retain(|_, created| now.duration_since(*created) <= TICKET_TTL);
        tickets.insert(ticket.clone(), now);
    }
    Ok(json_ok(
        rid,
        json!({ "ticket": ticket, "expiresIn": TICKET_TTL.as_secs() }),
    ))
}

async fn session_login<B: Backend>(
    state: &State<B>,
    body: &Bytes,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let Some(ticket) = json_field(body, "ticket") else {
        return Err(ApiError::invalid_param("缺少 ticket 字段"));
    };
    // 一次性：取出即作废，即使已过期也不回填。
    let valid = {
        let now = Instant::now();
        let mut tickets = state.tickets.lock().expect("ticket table poisoned");
        match tickets.remove(&ticket) {
            Some(created) => now.duration_since(created) <= TICKET_TTL,
            None => false,
        }
    };
    if !valid {
        tracing::warn!(
            fingerprint = %state.ctx.token.fingerprint(),
            "admin login failed: invalid ticket"
        );
        return Err(ApiError::unauthorized());
    }
    let ttl = session_ttl(&state.ctx.cfg);
    let (sid, csrf) = state.ctx.sessions.insert(Role::Operator, ttl);
    let mut resp = json_ok(
        rid,
        json!({
            "csrf": csrf,
            "role": "operator",
            "expiresIn": ttl.as_secs(),
        }),
    );
    resp.headers_mut()
        .append(SET_COOKIE, cookie_header(&sid, ttl.as_secs()));
    Ok(resp)
}

async fn session_logout<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    // 登出属于鉴权流程：readonly 模式下依然允许（否则默认只读时控制台无法退出）。
    let caller = require_read(state, headers)?;
    verify_csrf(&caller, headers)?;
    if let Some(sid) = &caller.sid {
        state.ctx.sessions.remove(sid);
    }
    let mut resp = json_ok(rid, json!({ "loggedOut": true }));
    resp.headers_mut().append(SET_COOKIE, clear_cookie_header());
    Ok(resp)
}

struct Caller {
    bearer: bool,
    session: Option<Session>,
    sid: Option<String>,
}

impl Caller {
    fn is_operator(&self) -> bool {
        self.bearer
            || self
                .session
                .as_ref()
                .is_some_and(|session| session.role == Role::Operator)
    }
}

fn authenticate<B: Backend>(state: &State<B>, headers: &HeaderMap) -> Option<Caller> {
    if let Some(token) = auth::bearer(headers) {
        if state.ctx.token.verify(&token) {
            return Some(Caller {
                bearer: true,
                session: None,
                sid: None,
            });
        }
        tracing::warn!(
            fingerprint = %state.ctx.token.fingerprint(),
            "admin auth failed: bearer token mismatch"
        );
    }
    let sid = auth::cookie(headers, COOKIE_NAME)?;
    let session = state.ctx.sessions.get(&sid, session_ttl(&state.ctx.cfg))?;
    Some(Caller {
        bearer: false,
        session: Some(session),
        sid: Some(sid),
    })
}

fn require_read<B: Backend>(state: &State<B>, headers: &HeaderMap) -> Result<Caller, ApiError> {
    authenticate(state, headers).ok_or_else(ApiError::unauthorized)
}

/// 会话写入必须带 \`X-CSRF-Token\`；Bearer 视为受信客户端（无浏览器 CSRF 面）。
fn verify_csrf(caller: &Caller, headers: &HeaderMap) -> Result<(), ApiError> {
    if caller.bearer {
        return Ok(());
    }
    let Some(session) = caller.session.as_ref() else {
        return Err(ApiError::unauthorized());
    };
    let given = headers
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if given == session.csrf {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "ADMIN_FORBIDDEN_CSRF",
            "CSRF 校验失败",
        ))
    }
}

/// 玩家写端点守卫：readonly 一律 403（即使 Bearer）；
/// 否则 Bearer 放行，Cookie 会话需 CSRF。
fn require_write<B: Backend>(state: &State<B>, headers: &HeaderMap) -> Result<Caller, ApiError> {
    if state.ctx.cfg.readonly {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "ADMIN_FORBIDDEN_READONLY",
            "管理面处于只读模式",
        ));
    }
    let caller = require_read(state, headers)?;
    verify_csrf(&caller, headers)?;
    Ok(caller)
}

async fn timed<F, T>(fut: F) -> Result<T, ApiError>
where
    F: Future<Output = T>,
{
    match tokio::time::timeout(BACKEND_TIMEOUT, fut).await {
        Ok(value) => Ok(value),
        Err(_) => {
            tracing::warn!("admin backend call timed out");
            Err(ApiError::timeout())
        }
    }
}

async fn backend_call<F, T>(fut: F) -> Result<T, ApiError>
where
    F: Future<Output = Result<T, BackendError>>,
{
    timed(fut).await?.map_err(|err| {
        tracing::warn!(error = %err, "admin backend error");
        ApiError::shard_unavailable()
    })
}

fn console<B: Backend>(
    ctx: &ManageContext<B>,
    method: &Method,
    path: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    if !ctx.cfg.enable_console {
        return Err(ApiError::not_found("控制台未启用"));
    }
    only_get(method)?;
    let (body, content_type): (&'static str, &'static str) = match path {
        "/console" | "/console/" => (
            include_str!("../templates/console.html"),
            "text/html; charset=utf-8",
        ),
        "/console/static/console.css" => (
            include_str!("../static/console.css"),
            "text/css; charset=utf-8",
        ),
        "/console/static/modules.js" => (
            include_str!("../static/modules.js"),
            "text/javascript; charset=utf-8",
        ),
        "/console/static/players.js" => (
            include_str!("../static/players.js"),
            "text/javascript; charset=utf-8",
        ),
        "/console/static/player-backup.js" => (
            include_str!("../static/player-backup.js"),
            "text/javascript; charset=utf-8",
        ),
        "/console/static/player-mail.js" => (
            include_str!("../static/player-mail.js"),
            "text/javascript; charset=utf-8",
        ),
        "/console/static/capture.js" => (
            include_str!("../static/capture.js"),
            "text/javascript; charset=utf-8",
        ),
        "/console/static/console.js" => (
            include_str!("../static/console.js"),
            "text/javascript; charset=utf-8",
        ),
        _ => return Err(ApiError::not_found("页面不存在")),
    };
    let resp = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .body(Full::new(Bytes::from_static(body.as_bytes())))
        .expect("static console response");
    Ok(resp)
}

fn only_get(method: &Method) -> Result<(), ApiError> {
    if method == Method::GET || method == Method::HEAD {
        Ok(())
    } else {
        Err(ApiError::method_not_allowed())
    }
}

fn only_post(method: &Method) -> Result<(), ApiError> {
    if method == Method::POST {
        Ok(())
    } else {
        Err(ApiError::method_not_allowed())
    }
}

fn check_declared_len(headers: &HeaderMap, max: usize) -> Result<(), ApiError> {
    if let Some(len) = headers
        .get(hyper::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        if len > max as u64 {
            return Err(ApiError::too_large(format!("请求体超过上限 {} 字节", max)));
        }
    }
    Ok(())
}

/// 限量读取请求体：先按 content-length 拒绝，再按实际字节数兜底（防 chunked 绕过）。
async fn read_body(body: Incoming, max: usize) -> Result<Bytes, ApiError> {
    let collected = Limited::new(body, max).collect().await.map_err(|err| {
        if err.is::<LengthLimitError>() {
            ApiError::too_large(format!("请求体超过上限 {} 字节", max))
        } else {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "ADMIN_INVALID_PARAM",
                format!("读取请求体失败: {err}"),
            )
        }
    })?;
    Ok(collected.to_bytes())
}

fn parse_input<T: serde::de::DeserializeOwned + 'static>(
    body: &[u8],
    message: &str,
) -> Result<T, ApiError> {
    dtnext_json::from_slice(body).map_err(|_| ApiError::invalid_param(message))
}

fn json_field(body: &Bytes, name: &str) -> Option<String> {
    let mut value: Value = dtnext_json::from_slice(body).ok()?;
    match value.get_mut(name)?.take() {
        Value::String(text) => Some(text),
        _ => None,
    }
}

fn json_response(status: StatusCode, body: Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Full::new(Bytes::from(body.to_string())))
        .expect("admin json response")
}

fn json_ok(rid: &str, data: Value) -> Response<Full<Bytes>> {
    let mut body = json!({ "ok": true, "requestId": rid });
    body["data"] = data;
    json_response(StatusCode::OK, body)
}

fn with_security(mut resp: Response<Full<Bytes>>, cache: &'static str) -> Response<Full<Bytes>> {
    let headers = resp.headers_mut();
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert("cache-control", HeaderValue::from_static(cache));
    headers.insert("content-security-policy", HeaderValue::from_static(CSP));
    resp
}

fn session_ttl(cfg: &dtnext_config::ManageConfig) -> Duration {
    const MIN_SESSION_TTL_SECONDS: u64 = 60;
    Duration::from_secs(cfg.session_ttl_sec.max(MIN_SESSION_TTL_SECONDS))
}

fn cookie_header(sid: &str, max_age: u64) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={sid}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}"
    ))
    .expect("valid session cookie")
}

fn clear_cookie_header() -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0"
    ))
    .expect("valid clear cookie")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

fn player_limit(query: &str) -> Result<usize, ApiError> {
    let Some(raw) = query_param(query, "limit") else {
        return Ok(DEFAULT_PLAYER_LIMIT);
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(DEFAULT_PLAYER_LIMIT);
    }
    let value: usize = raw
        .parse()
        .map_err(|_| ApiError::invalid_param("limit 必须是正整数"))?;
    Ok(value.clamp(1, MAX_PLAYER_LIMIT))
}

fn query_param(query: &str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        if pct_decode(key) == name {
            return Some(pct_decode(value));
        }
    }
    None
}

/// 百分号解码 + \`+\` → 空格；非法转义按字面保留。
fn pct_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                match (hi, lo) {
                    (Some(hi), Some(lo)) => {
                        out.push((hi * 16 + lo) as u8);
                        i += 3;
                    }
                    _ => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct ApiError {
    status: StatusCode,
    code: &'static str,
    msg: String,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status,
            code,
            msg: msg.into(),
        }
    }

    fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "ADMIN_UNAUTHORIZED",
            "缺少或无效的管理凭据",
        )
    }

    fn forbidden_origin() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "ADMIN_FORBIDDEN_ORIGIN",
            "请求来源不在允许列表",
        )
    }

    fn not_found(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "ADMIN_NOT_FOUND", msg)
    }

    fn invalid_param(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "ADMIN_INVALID_PARAM", msg)
    }

    fn too_large(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, "ADMIN_TOO_LARGE", msg)
    }

    fn timeout() -> Self {
        Self::new(
            StatusCode::GATEWAY_TIMEOUT,
            "ADMIN_TIMEOUT",
            "分片读请求超时",
        )
    }

    fn delivery(error: ControlError) -> Self {
        match error {
            ControlError::Unavailable => Self::shard_unavailable(),
            ControlError::NotAdmitted => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_WRITE_NOT_SENT",
                "写入未提交，控制通道暂不可用。",
            ),
            ControlError::OutcomeUnknown => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_WRITE_OUTCOME_UNKNOWN",
                "未收到最终写入回执，结果未知；请刷新核对，不要重复提交。",
            ),
        }
    }

    fn shard_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "ADMIN_SHARD_UNAVAILABLE",
            "分片不可用",
        )
    }

    fn method_not_allowed() -> Self {
        Self::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "ADMIN_METHOD_NOT_ALLOWED",
            "方法不允许",
        )
    }

    fn into_response(self, rid: &str) -> Response<Full<Bytes>> {
        json_response(
            self.status,
            json!({
                "ok": false,
                "requestId": rid,
                "error": { "code": self.code, "msg": self.msg },
            }),
        )
    }
}
