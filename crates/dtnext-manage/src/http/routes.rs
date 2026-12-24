use super::access::{require_read, require_write, session_login, session_logout, session_ticket};
use super::commands::{building_fast_forward, import_save, operator_backup, operator_mail};
use super::console::console;
use super::gold::{issue_gold_grant, use_gold_grant};
use super::protocol::{
    decode_path_segment, json_ok, only_get, only_post, parse_input, query_param, read_body,
    ApiError,
};
use super::queries::{catalog, config, health, partition, player_detail, players, shard_detail};
use super::stronghold::stronghold;
use super::{backend_call, capture, State};
use crate::auth;
use crate::backend::{Backend, SaveImportMode};
use bytes::Bytes;
use dtnext_ops::backup::{BackupAction, BackupOperation};
use dtnext_ops::mail::{MailDraft, MailOperation};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::HeaderMap;
use hyper::{Method, Response, StatusCode};
use serde_json::json;

const SAVE_BODY_LIMIT: usize = 8 * 1024 * 1024;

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

pub(super) async fn route<B: Backend>(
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

    let Some(rest) = path.strip_prefix("/admin/v1/") else {
        return Err(ApiError::not_found("接口不存在"));
    };
    let segs: Vec<String> = rest
        .split('/')
        .filter(|s| !s.is_empty())
        .map(decode_path_segment)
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
            let body = read_body(&headers, incoming, SAVE_BODY_LIMIT).await?;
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
                let body = read_body(&headers, incoming, SAVE_BODY_LIMIT).await?;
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
        read_body(&headers, incoming, state.ctx.cfg.max_body_bytes).await?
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
                health(state, &headers, rid)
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
                config(state, &headers, rid)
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
                session_ticket(state, &headers, &body, rid)
            }
            ("session", "login") => {
                only_post(method)?;
                session_login(state, &body, rid)
            }
            ("session", "logout") => {
                only_post(method)?;
                session_logout(state, &headers, rid)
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
                    let (caller, input) = if is_read {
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
                    require_write(state, &headers)?;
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
                    let edit = if is_read {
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
                        require_write(state, &headers)?;
                        if !state.local_listener {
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
                    require_write(state, &headers)?;
                    if !state.local_listener {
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
