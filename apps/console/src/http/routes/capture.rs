use std::borrow::Cow;

use dtnext_ops::capture::{CaptureQuery, CaptureRecord, CaptureStats, MAX_LIST_LIMIT};
use serde::Serialize;
use serde_json::json;

use super::{unknown_route, AdminRequest, Reply};
use crate::backend::{Backend, CaptureIngest};
use crate::http::params::Query;
use crate::http::protocol::{parse_input, ApiError};
use crate::http::timed;

const DEFAULT_CAPTURE_LIMIT: usize = 100;
const MAX_INGEST_ITEMS: usize = 200;

fn parse_query(query: &Query<'_>) -> Result<CaptureQuery, ApiError> {
    let status_class = query.nonblank("status").map(|raw| {
        let raw = raw.trim();
        let digit = raw.strip_suffix("xx").unwrap_or(raw);
        let class: u16 = digit
            .parse()
            .map_err(|_| ApiError::invalid_param("status 必须是 2xx/4xx/5xx 或 2/4/5"))?;
        if !(1..=5).contains(&class) {
            return Err(ApiError::invalid_param("status 类别必须在 1..=5"));
        }
        Ok(class)
    });
    let filter = |name| query.nonblank(name).map(str::to_owned);
    Ok(CaptureQuery {
        limit: query
            .number("limit", "limit 必须是正整数")?
            .unwrap_or(DEFAULT_CAPTURE_LIMIT)
            .clamp(1, MAX_LIST_LIMIT),
        offset: query
            .number("offset", "offset 必须是非负整数")?
            .unwrap_or(0),
        method: filter("method"),
        text: filter("text"),
        status_class: status_class.transpose()?,
        since_cursor: query.number("since", "since 必须是非负整数游标")?,
        source: filter("source"),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CaptureExport {
    exported_at_ms: u64,
    stats: CaptureStats,
    items: Vec<CaptureRecord>,
}

#[derive(Serialize)]
struct CaptureDetail {
    item: CaptureRecord,
}

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) async fn capture(&self, path: &[Cow<'_, str>], body: &[u8]) -> Reply {
        let backend = &self.state.ctx.backend;
        match path {
            [] => {
                self.authorize_read()?;
                let page = timed(backend.capture_list(parse_query(&self.query)?)).await?;
                self.ok(page)
            }
            [action] if action == "clear" => {
                self.authorize_session_action()?;
                let cleared = timed(backend.capture_clear()).await?;
                self.ok(json!({ "cleared": cleared }))
            }
            [action] if action == "ingest" => {
                self.authorize_session_action()?;
                let batch: CaptureIngest = parse_input(body, "抓包上报体不是合法 JSON")?;
                if batch.items.is_empty() {
                    return Err(ApiError::invalid_param("items 不能为空"));
                }
                if batch.items.len() > MAX_INGEST_ITEMS {
                    return Err(ApiError::invalid_param(format!(
                        "单次上报最多 {MAX_INGEST_ITEMS} 条"
                    )));
                }
                let accepted = timed(backend.capture_ingest(batch)).await?;
                self.ok(json!({ "accepted": accepted }))
            }
            [action] if action == "export" => {
                self.authorize_read()?;
                let page = timed(backend.capture_export()).await?;
                self.ok(CaptureExport {
                    exported_at_ms: dtnext_config::clock::wall_millis(),
                    stats: page.stats,
                    items: page.items,
                })
            }
            [seq] => {
                self.authorize_read()?;
                let seq = seq
                    .parse()
                    .map_err(|_| ApiError::invalid_param("序号必须是正整数"))?;
                let item = timed(backend.capture_get(seq))
                    .await?
                    .ok_or_else(|| ApiError::not_found("该序号已不在抓包环中"))?;
                self.ok(CaptureDetail { item })
            }
            _ => Err(unknown_route()),
        }
    }
}
