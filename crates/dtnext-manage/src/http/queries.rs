use super::access::Caller;
use super::protocol::{only_get, ApiError, Reply};
use super::{backend_call, AdminRequest};
use crate::{Backend, CatalogEntry, PlayerListEntry};
use dtnext_ops::read_timing::{self, PartitionTiming};
use hyper::header::HeaderMap;
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Instant;

const PARTITION_LIMIT: usize = 256 * 1024;
const PREVIEW_CHARS: usize = 2_000;
const DEFAULT_PLAYER_LIMIT: usize = 50;
const MAX_PLAYER_LIMIT: usize = 200;

#[derive(Serialize)]
struct PlayerPage {
    items: Vec<PlayerListEntry>,
    truncated: bool,
    total: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogPage<'a> {
    content_hash: &'a Option<String>,
    server_time: i64,
    total: usize,
    offset: usize,
    limit: usize,
    entries: Vec<&'a CatalogEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_index: Option<&'a Option<Value>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Partition<'a> {
    uid: &'a str,
    key: &'a str,
    json: Option<Value>,
    raw_len: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    text_preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    read_timing: Option<PartitionTiming>,
}

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) fn health(&self) -> Reply {
        let ctx = &self.state.ctx;
        if ctx.cfg.health_public {
            only_get(self.method)?;
        } else {
            self.authorize_read()?;
        }
        self.ok(json!({
            "status": "ok",
            "version": ctx.version,
            "uptimeSec": ctx.uptime_secs(),
            "shards": ctx.backend.shard_count(),
            "readonly": ctx.cfg.readonly,
        }))
    }

    pub(super) fn config(&self) -> Reply {
        self.authorize_read()?;
        let cfg = &self.state.ctx.cfg;
        self.ok(json!({
            "readonly": cfg.readonly,
            "luaConsoleWrite": self.state.lua_console_ports.is_some(),
            "enableConsole": cfg.enable_console,
            "sessionTtlSec": self.session_ttl().as_secs(),
            "listen": cfg.listen,
            "healthPublic": cfg.health_public,
        }))
    }

    pub(super) async fn shard_stats(&self, view: &str) -> Reply {
        self.authorize_read()?;
        let ctx = &self.state.ctx;
        let stats = backend_call(ctx.backend.shard_stats()).await?;
        let mut data = json!({ "shards": stats });
        if view != "shards" {
            let players: usize = stats.iter().map(|s| s.players).sum();
            data["uptimeSec"] = json!(ctx.uptime_secs());
            data["shardCount"] = json!(stats.len());
            data["players"] = json!(players);
        }
        if view == "overview" {
            data["version"] = json!(ctx.version);
            data["storeDegraded"] = json!(stats.iter().any(|s| !s.store_ok));
            data["readonly"] = json!(ctx.cfg.readonly);
            data["sessions"] = json!(ctx.sessions.len());
            data["resources"] = json!(ctx.runtime_resources);
            data["apRegeneration"] = json!(ctx.runtime_ap_regeneration);
        }
        self.ok(data)
    }

    pub(super) async fn shard_detail(&self, id: &str) -> Reply {
        self.authorize_read()?;
        let id = id
            .parse()
            .map_err(|_| ApiError::invalid_param("分片 id 必须是数字"))?;
        let stat = backend_call(self.state.ctx.backend.shard_stat(id))
            .await?
            .ok_or_else(|| ApiError::not_found("分片不存在"))?;
        self.ok(stat)
    }

    pub(super) async fn players(&self) -> Reply {
        self.authorize_read()?;
        let limit = self
            .query
            .number("limit", "limit 必须是正整数")?
            .unwrap_or(DEFAULT_PLAYER_LIMIT)
            .clamp(1, MAX_PLAYER_LIMIT);
        let q = self.query.get("q").unwrap_or_default();
        let page = backend_call(self.state.ctx.backend.list_players(q, limit)).await?;
        self.ok(PlayerPage {
            truncated: page.total > page.entries.len(),
            total: page.total,
            items: page.entries,
        })
    }

    pub(super) async fn player_detail(&self, uid: &str) -> Reply {
        self.authorize_read()?;
        let meta = backend_call(self.state.ctx.backend.player_meta(uid))
            .await?
            .ok_or_else(|| ApiError::not_found("玩家不存在"))?;
        self.ok(meta)
    }

    pub(super) fn catalog(&self, module: &str) -> Reply {
        self.authorize_read()?;
        let ctx = &self.state.ctx;
        let catalog = &ctx.catalog;
        let rows = catalog
            .entries(module)
            .ok_or_else(|| ApiError::not_found("内容分类不存在"))?;
        let raw = self.query.get("q").unwrap_or_default();
        if raw.chars().count() > 100 {
            return Err(ApiError::invalid_param("搜索词最多 100 字"));
        }
        let page_param = |name| {
            self.query
                .parse::<usize>(name, "limit 和 offset 必须是非负整数")
        };
        let limit = page_param("limit")?.unwrap_or(40).clamp(1, 100);
        let offset = page_param("offset")?.unwrap_or(0);
        let needle = raw.trim().to_lowercase();
        let mut entries = Vec::with_capacity(limit);
        let total = if needle.is_empty() {
            entries.extend(rows.iter().skip(offset).take(limit));
            rows.len()
        } else {
            let mut total = 0;
            for entry in rows {
                if [&entry.id, &entry.name, &entry.kind]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&needle))
                {
                    if total >= offset && entries.len() < limit {
                        entries.push(entry);
                    }
                    total += 1;
                }
            }
            total
        };
        self.ok(CatalogPage {
            content_hash: &catalog.content_hash,
            server_time: ctx.clock.server_time_seconds(),
            total,
            offset,
            limit,
            entries,
            image_index: (module == "pools").then_some(&catalog.pool_image_index),
        })
    }

    pub(super) async fn partition(&self, uid: &str, key: &str) -> Reply {
        let caller = self.authorize_read()?;
        let ctx = &self.state.ctx;
        let trace = (self.state.local_listener && matches!(caller, Caller::Bearer))
            .then(|| save_trace_id(self.headers, key))
            .flatten();
        let call = backend_call(ctx.backend.read_partition(
            uid,
            key,
            ctx.clock.server_time_seconds(),
            trace,
        ))
        .await;
        if let Some(id) = trace.filter(|_| call.is_err()) {
            tracing::debug!(trace_id = %id, partition = key, "desktop save reply unavailable");
        }
        let read = call?;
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
        let text_preview = decoded.is_err().then(|| {
            String::from_utf8_lossy(&bytes)
                .chars()
                .take(PREVIEW_CHARS)
                .collect()
        });
        let mut read_timing = read
            .timing
            .filter(|timing| trace == Some(timing.id.as_str()));
        if let Some(timing) = &mut read_timing {
            timing.response_json_us = json_us;
            tracing::debug!(trace_id = %timing.id, partition = key, response_json_us = ?json_us,
                "desktop save response decoding");
        }
        self.ok(Partition {
            uid,
            key,
            json: decoded.ok(),
            raw_len,
            text_preview,
            read_timing,
        })
    }
}

const SAVE_TRACE_HEADER: &str = "x-dtnext-save-trace";

fn save_trace_id<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    // 诊断日志只接收已知分区名和固定格式的跟踪编号。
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
