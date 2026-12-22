pub mod capture {
    use serde::Serialize;

    #[derive(Debug, Clone, Default, serde::Deserialize)]
    #[serde(default)]
    pub struct CaptureIngestItem {
        /// 单条来源（空则用批次缺省来源）。
        pub source: String,
        pub at_ms: Option<u64>,
        pub method: String,
        pub path: String,
        pub query: String,
        pub status: u16,
        pub duration_ms: u64,
        pub uid: Option<String>,
        pub user_agent: Option<String>,
        /// 已按 UTF-8 解码的 body；非文本 body 由上报方丢弃并写 `note`。
        pub req_body: Option<String>,
        pub resp_body: Option<String>,
        pub note: Option<String>,
    }

    #[derive(Debug, Clone, Default, serde::Deserialize)]
    #[serde(default)]
    pub struct CaptureIngest {
        /// 缺省来源（单条 `item.source` 可覆盖）。
        pub source: String,
        pub items: Vec<CaptureIngestItem>,
    }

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
}

pub mod read_timing {
    //! Optional, payload-free measurements for a local desktop save read.
    use serde::Serialize;
    use std::time::{Duration, Instant};

    #[derive(Debug, Default, Clone, Copy, Serialize)]
    #[serde(tag = "state", content = "micros", rename_all = "camelCase")]
    pub enum Phase {
        #[default]
        NotRun,
        Unmeasured,
        Measured(u64),
    }

    impl Phase {
        pub fn observe<T>(phase: Option<&mut Self>, action: impl FnOnce() -> T) -> T {
            let Some(phase) = phase else { return action() };
            let start = Instant::now();
            let value = action();
            let observed = micros(start.elapsed());
            *phase = Self::Measured(match *phase {
                Self::Measured(previous) => previous.saturating_add(observed),
                _ => observed,
            });
            value
        }
    }

    pub fn micros(duration: Duration) -> u64 {
        duration.as_micros().try_into().unwrap_or(u64::MAX)
    }

    #[derive(Debug, Default, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct PartitionTiming {
        pub id: String,
        pub queue_us: u64,
        pub shard_us: u64,
        pub database: Phase,
        pub rules: Phase,
        pub response_json_us: Option<u64>,
    }
}
