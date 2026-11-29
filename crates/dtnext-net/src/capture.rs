//! 服务端 HTTP 抓包（管理控制台「抓包」页的数据源）。
//!
//! 记录「客户端 → 私服」在游戏端口上的**解密后** HTTP 请求/响应：方法、路径、状态码、
//! 耗时、uid、UA，以及有限长度的 body。设计约束：
//!
//! - 保留条数与单条正文上限由服务端 [capture] 配置；
//!   超限的 body 只记录长度，不截断复制（避免把 1.3MB 的 syncData 每次复制一遍）。
//! - JSON body 会对 `secret` / `token` / `password` / `phone` 等字段脱敏，urlencoded 同理。
//! - 不落盘、不上报网络，进程退出即丢：这是调试工具，不是审计日志（审计见管理面设计 §5）。
//!
//! 管理线程通过 [`Capture::list`] / [`Capture::get`] 只读快照；写入发生在每个请求结束的
//! reactor 线程，两者用短路锁互斥（临界区只做内存拷贝，不含 await）。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// 单次列表查询最多返回的条数（管理面兜底，防止一次拖走整环）。
pub const MAX_LIST_LIMIT: usize = 200;

/// 需要脱敏的字段名（大小写不敏感；JSON key 与 urlencoded 字段共用）。
const SENSITIVE_KEYS: &[&str] = &[
    "secret",
    "token",
    "servertoken",
    "granttoken",
    "password",
    "access_token",
    "accesstoken",
    "refresh_token",
    "refreshtoken",
    "phone",
    "smscode",
    "sms_code",
    "idcard",
    "id_card",
    "captcha",
    "email",
    "new_password",
    "newpassword",
    "old_password",
    "oldpassword",
];

/// 一条已完成的请求记录。body 已脱敏；`*_truncated` 表示 body 超限未记录。
#[derive(Clone, Debug)]
pub struct CaptureRecord {
    pub seq: u64,
    /// 记录来源：`server` 为本服游戏端口，其余为外部上报（如 `official-pc`）。
    pub source: String,
    /// Unix 毫秒（服务端时钟；外部上报可携带客户端时间）。
    pub at_ms: u64,
    pub method: String,
    pub path: String,
    pub query: String,
    pub status: u16,
    pub duration_ms: u64,
    pub uid: Option<String>,
    pub user_agent: Option<String>,
    pub req_bytes: usize,
    pub resp_bytes: usize,
    pub req_body: Option<String>,
    pub resp_body: Option<String>,
    pub req_truncated: bool,
    pub resp_truncated: bool,
    /// 未记录 body 的原因（如 gzip / 超限 / 非 UTF-8）。
    pub note: Option<String>,
}

/// 抓包环的统计。
#[derive(Clone, Copy, Debug, Default)]
pub struct CaptureStats {
    pub capacity: usize,
    pub stored: usize,
    /// 因容量上限被淘汰的条数。
    pub dropped: u64,
    /// 最近分配的序号（未必还在环里）。
    pub last_seq: u64,
}

/// 列表过滤条件（全部可选；`text` 同时匹配 path/query/uid）。
#[derive(Clone, Debug, Default)]
pub struct CaptureFilter {
    pub limit: usize,
    pub offset: usize,
    pub method: Option<String>,
    pub text: Option<String>,
    /// 状态码类别：2 表示 2xx、4 表示 4xx、5 表示 5xx。
    pub status_class: Option<u16>,
    /// 只返回 seq > since 的记录（增量拉取）。
    pub since_seq: Option<u64>,
    /// 只返回指定来源（`server` / `official-pc` …）。
    pub source: Option<String>,
}

/// 外部抓包上报的一条记录：body 是原始字节，入库时统一走脱敏/截断规则。
#[derive(Clone, Debug, Default)]
pub struct IngestItem {
    pub source: String,
    pub at_ms: Option<u64>,
    pub method: String,
    pub path: String,
    pub query: String,
    pub status: u16,
    pub duration_ms: u64,
    pub uid: Option<String>,
    pub user_agent: Option<String>,
    pub req_body: Option<Vec<u8>>,
    pub resp_body: Option<Vec<u8>>,
    pub note: Option<String>,
}

/// 请求进行中的草稿：reactor 在请求开始时创建，请求结束时交给 [`Capture::finish`]。
pub struct CaptureDraft {
    seq: u64,
    source: String,
    at_ms: u64,
    method: String,
    path: String,
    query: String,
    uid: Option<String>,
    user_agent: Option<String>,
    req_bytes: usize,
    req_body: Option<String>,
    req_truncated: bool,
    note: Option<String>,
    body_limit: usize,
}

impl CaptureDraft {
    pub(crate) fn disabled() -> Self {
        Self::new(0, "", 0, "", "", "", None, None, 0)
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// 来源标识（`server` / `official-pc` …）。
    pub fn source(&self) -> &str {
        &self.source
    }

    /// 记录请求体（调用方已把整个 body 读进内存）。超限时只记长度。
    pub fn set_request_body(&mut self, body: &[u8]) {
        self.req_bytes = body.len();
        let view = view_body(body, self.body_limit);
        self.req_body = view.text;
        self.req_truncated = view.truncated;
        if let Some(note) = view.note {
            self.note = Some(format!("请求体：{note}"));
        }
    }

    /// SDK 账号请求只记录字节数，不把账号或实名资料写入抓包环。
    pub fn omit_request_body(&mut self, byte_len: usize) {
        self.req_bytes = byte_len;
        self.req_body = None;
        self.req_truncated = false;
        self.note = Some("请求体：本地 SDK 账号资料不采集".to_string());
    }

    /// 鉴权后回填真实 uid（未鉴权端点可保持头部 uid 或空）。
    pub fn set_uid(&mut self, uid: &str) {
        if !uid.is_empty() {
            self.uid = Some(uid.to_string());
        }
    }
}

impl CaptureDraft {
    #[allow(clippy::too_many_arguments)]
    fn new(
        seq: u64,
        source: &str,
        at_ms: u64,
        method: &str,
        path: &str,
        query: &str,
        uid: Option<String>,
        user_agent: Option<String>,
        body_limit: usize,
    ) -> Self {
        Self {
            seq,
            source: source.to_string(),
            at_ms,
            method: method.to_string(),
            path: path.to_string(),
            query: query.to_string(),
            uid,
            user_agent,
            req_bytes: 0,
            req_body: None,
            req_truncated: false,
            note: None,
            body_limit,
        }
    }
}

struct Inner {
    capacity: usize,
    next_seq: u64,
    dropped: u64,
    records: VecDeque<CaptureRecord>,
}

/// 有界抓包环；所有请求线程与管理线程共享同一个 `Arc<Capture>`。
pub struct Capture {
    inner: Mutex<Inner>,
    body_limit: usize,
    enabled: bool,
}

impl Capture {
    /// 创建抓包环并返回共享句柄。
    pub fn new(capacity: usize, body_limit: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                capacity,
                next_seq: 1,
                dropped: 0,
                records: VecDeque::new(),
            }),
            body_limit,
            enabled: capacity != 0,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn body_limit(&self) -> usize {
        self.body_limit
    }

    /// 开始记录一个请求；返回的草稿由调用线程持有到请求结束。
    pub fn begin(
        &self,
        method: &str,
        path: &str,
        query: &str,
        uid: Option<String>,
        user_agent: Option<String>,
    ) -> CaptureDraft {
        self.begin_with_source("server", method, path, query, uid, user_agent)
    }

    /// 同 [`Capture::begin`]，但显式指定来源（例如外部抓包上报）。
    pub fn begin_with_source(
        &self,
        source: &str,
        method: &str,
        path: &str,
        query: &str,
        uid: Option<String>,
        user_agent: Option<String>,
    ) -> CaptureDraft {
        if !self.enabled {
            return CaptureDraft::disabled();
        }
        let mut inner = self.lock();
        let seq = inner.next_seq;
        inner.next_seq = inner.next_seq.saturating_add(1);
        drop(inner);
        CaptureDraft::new(
            seq,
            source,
            now_ms(),
            method,
            path,
            query,
            uid,
            user_agent,
            self.body_limit,
        )
    }

    /// 结束记录：写入状态码、响应体与耗时。
    ///
    /// `body` 为 `None` 表示调用方没有保留响应体（例如超过上限），此时只记 `resp_bytes`。
    pub fn finish(
        &self,
        draft: CaptureDraft,
        status: u16,
        resp_bytes: usize,
        body: Option<&[u8]>,
        duration_ms: u64,
    ) {
        if !self.enabled {
            return;
        }
        let view = match body {
            Some(bytes) => view_body(bytes, self.body_limit),
            None => BodyView {
                text: None,
                truncated: resp_bytes > self.body_limit,
                note: None,
            },
        };
        let mut note = draft.note;
        if let Some(extra) = view.note {
            note = Some(match note {
                Some(existing) => format!("{existing}；{extra}"),
                None => extra,
            });
        }
        let record = CaptureRecord {
            seq: draft.seq,
            source: draft.source,
            at_ms: draft.at_ms,
            method: draft.method,
            path: draft.path,
            query: draft.query,
            status,
            duration_ms,
            uid: draft.uid,
            user_agent: draft.user_agent,
            req_bytes: draft.req_bytes,
            resp_bytes,
            req_body: draft.req_body,
            resp_body: view.text,
            req_truncated: draft.req_truncated,
            resp_truncated: view.truncated,
            note,
        };
        let mut inner = self.lock();
        inner.records.push_back(record);
        while inner.records.len() > inner.capacity {
            inner.records.pop_front();
            inner.dropped = inner.dropped.saturating_add(1);
        }
    }

    /// 外部抓包上报：把已经成对的请求/响应写入同一个环。
    ///
    /// body 仍走与本地抓包相同的处理（超限只记长度、gzip 有界解压、敏感字段脱敏）；
    /// 序号与时间由本函数分配（`at_ms` 可由上报方给出时钟，缺省用本机时间）。
    pub fn ingest(&self, items: Vec<IngestItem>) -> usize {
        if !self.enabled {
            return 0;
        }
        let mut accepted = 0usize;
        for item in items {
            // Importers can report a relative request target or an absolute URL.
            // Exclude these routes completely so query, note, and malformed bodies
            // cannot leak credentials or identity data into the management ring.
            let uri = item.path.parse::<http::Uri>();
            let path = uri.as_ref().map_or_else(
                |_| item.path.split('?').next().unwrap_or(""),
                http::Uri::path,
            );
            let path = path.trim_end_matches('/');
            if dtnext_core::ops_gold::is_credential_path(path)
                || crate::server::is_account_capture_path(path)
                || path.strip_prefix("/auth").is_some_and(crate::server::is_account_capture_path)
            {
                continue;
            }
            let req = item
                .req_body
                .as_deref()
                .map(|bytes| view_body(bytes, self.body_limit))
                .unwrap_or(BodyView {
                    text: None,
                    truncated: false,
                    note: None,
                });
            let resp = item
                .resp_body
                .as_deref()
                .map(|bytes| view_body(bytes, self.body_limit))
                .unwrap_or(BodyView {
                    text: None,
                    truncated: false,
                    note: None,
                });
            let mut note = item.note;
            for (prefix, view) in [("请求体", &req), ("响应体", &resp)] {
                if let Some(extra) = view.note.as_ref() {
                    let merged = format!("{prefix}：{extra}");
                    note = Some(match note {
                        Some(existing) => format!("{existing}；{merged}"),
                        None => merged,
                    });
                }
            }
            let req_bytes = item.req_body.as_ref().map(|b| b.len()).unwrap_or(0);
            let resp_bytes = item.resp_body.as_ref().map(|b| b.len()).unwrap_or(0);
            let mut inner = self.lock();
            let seq = inner.next_seq;
            inner.next_seq = inner.next_seq.saturating_add(1);
            let record = CaptureRecord {
                seq,
                source: item.source,
                at_ms: item.at_ms.unwrap_or_else(now_ms),
                method: item.method,
                path: item.path,
                query: item.query,
                status: item.status,
                duration_ms: item.duration_ms,
                uid: item.uid,
                user_agent: item.user_agent,
                req_bytes,
                resp_bytes,
                req_body: req.text,
                resp_body: resp.text,
                req_truncated: req.truncated,
                resp_truncated: resp.truncated,
                note,
            };
            inner.records.push_back(record);
            while inner.records.len() > inner.capacity {
                inner.records.pop_front();
                inner.dropped = inner.dropped.saturating_add(1);
            }
            accepted += 1;
        }
        accepted
    }

    /// 最新优先的列表快照。
    pub fn list(&self, filter: &CaptureFilter) -> Vec<CaptureRecord> {
        let limit = filter.limit.clamp(1, MAX_LIST_LIMIT);
        let inner = self.lock();
        inner
            .records
            .iter()
            .rev()
            .filter(|record| matches_filter(record, filter))
            .skip(filter.offset)
            .take(limit)
            .cloned()
            .collect()
    }

    /// 按 seq 取单条（管理面详情页用，含 body）。
    pub fn get(&self, seq: u64) -> Option<CaptureRecord> {
        let inner = self.lock();
        inner.records.iter().find(|r| r.seq == seq).cloned()
    }

    /// 清空环，返回被清掉的条数。只影响内存，不触碰任何游戏状态。
    pub fn clear(&self) -> usize {
        let mut inner = self.lock();
        let dropped = inner.records.len();
        inner.records.clear();
        inner.dropped = 0;
        dropped
    }

    pub fn stats(&self) -> CaptureStats {
        let inner = self.lock();
        CaptureStats {
            capacity: inner.capacity,
            stored: inner.records.len(),
            dropped: inner.dropped,
            last_seq: inner.next_seq.saturating_sub(1),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // 抓包是旁路：锁中毒不应拖垮游戏面，直接复用内部值。
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

fn matches_filter(record: &CaptureRecord, filter: &CaptureFilter) -> bool {
    if let Some(since) = filter.since_seq {
        if record.seq <= since {
            return false;
        }
    }
    if let Some(method) = &filter.method {
        if !method.is_empty() && !record.method.eq_ignore_ascii_case(method) {
            return false;
        }
    }
    if let Some(source) = &filter.source {
        if !source.is_empty() && !record.source.eq_ignore_ascii_case(source) {
            return false;
        }
    }
    if let Some(class) = filter.status_class {
        if record.status / 100 != class {
            return false;
        }
    }
    if let Some(text) = &filter.text {
        let needle = text.trim().to_ascii_lowercase();
        if !needle.is_empty() {
            let hit = record.path.to_ascii_lowercase().contains(&needle)
                || record.query.to_ascii_lowercase().contains(&needle)
                || record
                    .uid
                    .as_deref()
                    .map(|uid| uid.to_ascii_lowercase().contains(&needle))
                    .unwrap_or(false);
            if !hit {
                return false;
            }
        }
    }
    true
}

struct BodyView {
    text: Option<String>,
    truncated: bool,
    note: Option<String>,
}

/// 把一个 body 变成可展示的文本：JSON 脱敏后重排，urlencoded 逐字段脱敏。
fn view_body(bytes: &[u8], limit: usize) -> BodyView {
    if bytes.is_empty() {
        return BodyView {
            text: None,
            truncated: false,
            note: None,
        };
    }
    if bytes.len() > limit {
        return BodyView {
            text: None,
            truncated: true,
            note: Some(format!(
                "body {} B 超过抓包上限 {} B，未记录",
                bytes.len(),
                limit
            )),
        };
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let Some(decoded) = gunzip_limited(bytes, limit) else {
            return BodyView {
                text: None,
                truncated: false,
                note: Some(format!(
                    "gzip body 解压失败或解压后超过上限 {limit} B，未记录"
                )),
            };
        };
        let Ok(text) = std::str::from_utf8(&decoded) else {
            return BodyView {
                text: None,
                truncated: false,
                note: Some("gzip 解压后不是 UTF-8，未记录".to_string()),
            };
        };
        return BodyView {
            text: Some(redact_body_text(text)),
            truncated: false,
            note: Some("gzip 已解压".to_string()),
        };
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return BodyView {
            text: None,
            truncated: false,
            note: Some("非 UTF-8 body 未记录".to_string()),
        };
    };
    BodyView {
        text: Some(redact_body_text(text)),
        truncated: false,
        note: None,
    }
}

/// 文本 body：能解析成 JSON 就按 key 脱敏并重排，否则按 urlencoded 逐字段脱敏。
fn redact_body_text(text: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(mut value) => {
            redact_json(&mut value);
            serde_json::to_string(&value).unwrap_or_else(|_| text.to_string())
        }
        Err(_) => redact_form(text),
    }
}

/// 有界解压：解压结果超过 `limit` 直接放弃（不做截断，避免半截 JSON 泄露未脱敏字段）。
fn gunzip_limited(bytes: &[u8], limit: usize) -> Option<Vec<u8>> {
    use std::io::Read;

    let mut decoder = flate2::read::GzDecoder::new(bytes);
    let mut out = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        match decoder.read(&mut buffer) {
            Ok(0) => return Some(out),
            Ok(read) => {
                if out.len() + read > limit {
                    return None;
                }
                out.extend_from_slice(&buffer[..read]);
            }
            Err(_) => return None,
        }
    }
}

fn redact_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if is_sensitive(key) {
                    *item = serde_json::Value::String("***".to_string());
                } else {
                    redact_json(item);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                redact_json(item);
            }
        }
        _ => {}
    }
}

fn redact_form(text: &str) -> String {
    if !text.contains('=') {
        return text.to_string();
    }
    text.split('&')
        .map(|pair| match pair.split_once('=') {
            Some((key, _)) if is_sensitive(key) => format!("{key}=***"),
            _ => pair.to_string(),
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn is_sensitive(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    SENSITIVE_KEYS.iter().any(|k| lower == *k)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}
