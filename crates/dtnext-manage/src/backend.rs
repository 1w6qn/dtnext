//! 管理面后端抽象。管理线程通过本 trait 访问分片，不持有玩家状态。
//!
//! 实现方在 dtnext-bin（桥接 ShardRouter 的控制通道）。本 crate 不依赖 dtnext-shard，
//! 便于 HTTP/鉴权层独立编译与审查。

use std::fmt;

/// 单个分片的只读统计。
#[derive(Debug, Clone, Default)]
pub struct ShardStat {
    pub id: usize,
    pub players: usize,
    /// 状态库是否可用（打开失败时 shard 仍运行但无持久化）。
    pub store_ok: bool,
    /// 当前 WAL 字节数（粗略，用于概览）。
    pub wal_bytes: u64,
}

/// 玩家列表项（列表页只给必要字段）。
#[derive(Debug, Clone)]
pub struct PlayerListEntry {
    pub uid: String,
    pub shard: usize,
}

#[derive(Default)]
pub struct PlayerList {
    pub entries: Vec<PlayerListEntry>,
    pub total: usize,
}

/// 玩家元信息（不含分区内容）。
#[derive(Debug, Clone)]
pub struct PlayerMeta {
    pub uid: String,
    pub shard: usize,
    pub version: u64,
    pub partitions: Vec<String>,
}

/// 一条服务端抓包记录。body 已脱敏；超限/二进制只给 `*_truncated` 与 `note`。
#[derive(Debug, Clone)]
pub struct CaptureEntry {
    pub seq: u64,
    /// 来源：`server` 为本服游戏端口，其余为外部上报（如 `official-pc`）。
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
    pub req_body: Option<String>,
    pub resp_body: Option<String>,
    pub req_truncated: bool,
    pub resp_truncated: bool,
    pub note: Option<String>,
}

/// 抓包环统计。
#[derive(Debug, Clone, Copy, Default)]
pub struct CaptureStats {
    pub capacity: usize,
    pub stored: usize,
    pub dropped: u64,
    pub last_seq: u64,
}

/// `GET /admin/v1/capture` 的查询条件（全部可选）。
#[derive(Debug, Clone, Default)]
pub struct CaptureQuery {
    pub limit: usize,
    pub offset: usize,
    pub method: Option<String>,
    pub text: Option<String>,
    pub status_class: Option<u16>,
    pub since_seq: Option<u64>,
    /// 只返回指定来源。
    pub source: Option<String>,
}

/// 外部抓包上报的单条记录（`POST /admin/v1/capture/ingest`）。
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

/// 一次外部抓包上报。
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct CaptureIngest {
    /// 缺省来源（单条 `item.source` 可覆盖）。
    pub source: String,
    pub items: Vec<CaptureIngestItem>,
}

/// 后端错误：分片不可用、超时等。
#[derive(Debug, Clone)]
pub struct BackendError(pub String);

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SaveImportMode {
    Preview,
    Create,
    Replace,
}

pub struct SaveImport {
    pub source_uid: Option<String>,
    pub nickname: Option<String>,
    pub level: Option<i64>,
    pub existed: bool,
}

pub enum SaveImportError {
    Invalid(&'static str),
    Conflict(&'static str),
    Unavailable(BackendError),
}

/// 管理面后端。实现方负责有界调用与背压。
#[allow(async_fn_in_trait)]
pub trait Backend: Send + Sync {
    async fn shard_count(&self) -> usize;
    async fn shard_stats(&self) -> Vec<ShardStat>;
    async fn shard_stat(&self, id: usize) -> Result<Option<ShardStat>, BackendError>;
    async fn list_players(&self, prefix: &str, limit: usize) -> Result<PlayerList, BackendError>;
    async fn player_meta(&self, uid: &str) -> Result<Option<PlayerMeta>, BackendError>;
    /// 读取单个分区的原始 JSON 字节；分区不存在返回 Ok(None)。
    async fn read_partition(&self, uid: &str, key: &str) -> Result<Option<Vec<u8>>, BackendError>;
    async fn stronghold_admin(
        &self,
        now: i64,
        command: dtnext_core::ops_stronghold::Command,
    ) -> dtnext_core::ops_stronghold::Result;

    async fn operator_gold(
        &self,
        uid: &str,
        edit: dtnext_core::ops_gold::GoldEdit,
        request_id: &str,
    ) -> dtnext_core::ops_gold::GoldResult;

    async fn building_fast_forward(
        &self,
        uid: &str,
        now: i64,
        edit: dtnext_core::ops_building::FastForward,
    ) -> dtnext_core::ops_building::FastForwardResult;

    async fn operator_backup(
        &self,
        uid: &str,
        now: i64,
        operation: dtnext_core::ops_backup::BackupOperation,
        request_id: &str,
    ) -> dtnext_core::ops_backup::BackupResult;

    async fn operator_mail(
        &self,
        uid: &str,
        now: i64,
        operation: dtnext_core::ops_mail::MailOperation,
        request_id: &str,
    ) -> dtnext_core::ops_mail::MailResult;

    async fn import_save(
        &self,
        uid: &str,
        body: bytes::Bytes,
        mode: SaveImportMode,
    ) -> Result<SaveImport, SaveImportError>;

    /// 服务端 HTTP 抓包（内存环，最新优先）+ 环统计。
    async fn capture_list(&self, query: CaptureQuery) -> (Vec<CaptureEntry>, CaptureStats);
    /// 单条抓包详情（含 body）；序号已滑出环时返回 None。
    async fn capture_get(&self, seq: u64) -> Option<CaptureEntry>;
    /// 清空抓包环，返回清除条数（只影响内存，不是游戏状态写入）。
    async fn capture_clear(&self) -> usize;
    /// 外部抓包上报（例如官方客户端进程内的抓包代理），返回写入条数。
    async fn capture_ingest(&self, batch: CaptureIngest) -> usize;
}
