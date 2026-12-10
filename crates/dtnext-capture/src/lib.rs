//! Request-capture read models shared by collection and management adapters.

//! 游戏 HTTP 抓包环向管理面公开的查询和行格式。
use serde::Serialize;

pub const MAX_LIST_LIMIT: usize = 200;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSummary {
    /// 请求开始时分配，用于查询详情。
    pub seq: u64,
    /// 完成并入环时分配，用于增量分页。
    pub cursor: u64,
    pub source: String,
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
    pub req_truncated: bool,
    pub resp_truncated: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureRecord {
    #[serde(flatten)]
    pub summary: CaptureSummary,
    pub req_body: Option<String>,
    pub resp_body: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStats {
    pub capacity: usize,
    pub stored: usize,
    pub dropped: u64,
    /// 同一快照的入环游标，清空环后继续递增。
    pub last_seq: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturePage<T> {
    pub items: Vec<T>,
    pub stats: CaptureStats,
    /// 带上限的增量查询从这里续读。
    pub next_cursor: u64,
}

#[derive(Debug, Clone, Default)]
pub struct CaptureQuery {
    pub limit: usize,
    pub offset: usize,
    pub method: Option<String>,
    pub text: Option<String>,
    pub status_class: Option<u16>,
    pub since_cursor: Option<u64>,
    pub source: Option<String>,
}
