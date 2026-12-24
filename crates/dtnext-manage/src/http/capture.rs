use bytes::Bytes;
use http_body_util::Full;
use hyper::{header::HeaderMap, Method, Response};
use serde_json::json;

use super::access::{require_read, verify_csrf};
use super::protocol::{json_ok, only_get, only_post, query_param, ApiError};
use super::{timed, State};
use crate::backend::{Backend, CaptureIngest};
use dtnext_ops::capture::{CaptureQuery, MAX_LIST_LIMIT};

pub(super) async fn route<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    method: &Method,
    path: &[String],
    query: &str,
    body: &Bytes,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    match path {
        [] => {
            only_get(method)?;
            list(state, headers, query, rid).await
        }
        [action] => match action.as_str() {
            "clear" => {
                only_post(method)?;
                clear(state, headers, rid).await
            }
            "export" => {
                only_get(method)?;
                export(state, headers, rid).await
            }
            "ingest" => {
                only_post(method)?;
                ingest(state, headers, body, rid).await
            }
            seq => {
                only_get(method)?;
                detail(state, headers, seq, rid).await
            }
        },
        _ => Err(ApiError::not_found("接口不存在")),
    }
}

const DEFAULT_CAPTURE_LIMIT: usize = 100;
const MAX_INGEST_ITEMS: usize = 200;

fn parse_query(query: &str) -> Result<CaptureQuery, ApiError> {
    let limit = match query_param(query, "limit") {
        Some(raw) if !raw.trim().is_empty() => raw
            .trim()
            .parse::<usize>()
            .map_err(|_| ApiError::invalid_param("limit 必须是正整数"))?
            .clamp(1, MAX_LIST_LIMIT),
        _ => DEFAULT_CAPTURE_LIMIT,
    };
    let offset = match query_param(query, "offset") {
        Some(raw) if !raw.trim().is_empty() => raw
            .trim()
            .parse::<usize>()
            .map_err(|_| ApiError::invalid_param("offset 必须是非负整数"))?,
        _ => 0,
    };
    let method = query_param(query, "method").filter(|value| !value.trim().is_empty());
    let text = query_param(query, "text").filter(|value| !value.trim().is_empty());
    let status_class = match query_param(query, "status") {
        Some(raw) if !raw.trim().is_empty() => {
            let raw = raw.trim();
            let digit = raw.strip_suffix("xx").unwrap_or(raw);
            let class: u16 = digit
                .parse()
                .map_err(|_| ApiError::invalid_param("status 必须是 2xx/4xx/5xx 或 2/4/5"))?;
            if !(1..=5).contains(&class) {
                return Err(ApiError::invalid_param("status 类别必须在 1..=5"));
            }
            Some(class)
        }
        _ => None,
    };
    let since_cursor = match query_param(query, "since") {
        Some(raw) if !raw.trim().is_empty() => Some(
            raw.trim()
                .parse::<u64>()
                .map_err(|_| ApiError::invalid_param("since 必须是非负整数游标"))?,
        ),
        _ => None,
    };
    Ok(CaptureQuery {
        limit,
        offset,
        method,
        text,
        status_class,
        since_cursor,
        source: query_param(query, "source").filter(|value| !value.trim().is_empty()),
    })
}

async fn list<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    query: &str,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    require_read(state, headers)?;
    let filter = parse_query(query)?;
    let page = timed(state.ctx.backend.capture_list(filter)).await?;
    Ok(json_ok(rid, json!(page)))
}

async fn detail<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    seq: &str,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    require_read(state, headers)?;
    let seq: u64 = seq
        .parse()
        .map_err(|_| ApiError::invalid_param("序号必须是正整数"))?;
    match timed(state.ctx.backend.capture_get(seq)).await? {
        Some(entry) => Ok(json_ok(rid, json!({ "item": entry }))),
        None => Err(ApiError::not_found("该序号已不在抓包环中")),
    }
}

async fn export<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    require_read(state, headers)?;
    let page = timed(state.ctx.backend.capture_export()).await?;
    Ok(json_ok(rid, json!({
        "exportedAtMs": dtnext_config::clock::wall_millis(),
        "stats": page.stats,
        "items": page.items,
    })))
}

async fn clear<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let caller = require_read(state, headers)?;
    verify_csrf(&caller, headers)?;
    let cleared = timed(state.ctx.backend.capture_clear()).await?;
    Ok(json_ok(rid, json!({ "cleared": cleared })))
}

async fn ingest<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    body: &Bytes,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let caller = require_read(state, headers)?;
    verify_csrf(&caller, headers)?;
    let batch: CaptureIngest = dtnext_json::from_slice(body)
        .map_err(|_| ApiError::invalid_param("抓包上报体不是合法 JSON"))?;
    if batch.items.is_empty() {
        return Err(ApiError::invalid_param("items 不能为空"));
    }
    if batch.items.len() > MAX_INGEST_ITEMS {
        return Err(ApiError::invalid_param(format!(
            "单次上报最多 {MAX_INGEST_ITEMS} 条"
        )));
    }
    let accepted = timed(state.ctx.backend.capture_ingest(batch)).await?;
    Ok(json_ok(rid, json!({ "accepted": accepted })))
}
