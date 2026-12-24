use super::access::{authenticate, require_read, session_ttl, Caller};
use super::protocol::{json_ok, query_param, ApiError};
use super::{backend_call, State};
use crate::backend::Backend;
use bytes::Bytes;
use dtnext_ops::read_timing;
use http_body_util::Full;
use hyper::header::HeaderMap;
use hyper::Response;
use serde_json::{json, Value};
use std::time::Instant;

const PARTITION_LIMIT: usize = 256 * 1024;
const PREVIEW_CHARS: usize = 2_000;
const DEFAULT_PLAYER_LIMIT: usize = 50;
const MAX_PLAYER_LIMIT: usize = 200;

pub(super) fn health<B: Backend>(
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

pub(super) async fn shard_detail<B: Backend>(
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

pub(super) async fn players<B: Backend>(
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

pub(super) async fn player_detail<B: Backend>(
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

pub(super) async fn partition<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    uid: &str,
    key: &str,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let caller = require_read(state, headers)?;
    let trace = (state.local_listener && matches!(caller, Caller::Bearer))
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

pub(super) fn catalog<B: Backend>(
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

pub(super) fn config<B: Backend>(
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
            "sessionTtlSec": session_ttl(&state.ctx.cfg).as_secs(),
            "listen": state.ctx.cfg.listen,
            "healthPublic": state.ctx.cfg.health_public,
        }),
    ))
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
