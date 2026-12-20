use dtnext_ops::capture::{CapturePage, CaptureQuery, CaptureRecord, CaptureSummary};
use dtnext_ops::read_timing::PartitionTiming;
use std::fmt;

#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShardStat {
    pub id: usize,
    pub players: usize,
    pub store_ok: bool,
    pub wal_bytes: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PlayerListEntry {
    pub uid: String,
    pub shard: usize,
}

#[derive(Default)]
pub struct PlayerList {
    pub entries: Vec<PlayerListEntry>,
    pub total: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PlayerMeta {
    pub uid: String,
    pub shard: usize,
    pub version: u64,
    pub partitions: Vec<String>,
}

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
    OutcomeUnknown,
    Unavailable(BackendError),
}

pub struct PartitionRead {
    pub bytes: Option<Vec<u8>>,
    pub timing: Option<PartitionTiming>,
}

#[allow(async_fn_in_trait)]
pub trait Backend: Send + Sync {
    async fn shard_count(&self) -> usize;
    async fn shard_stats(&self) -> Vec<ShardStat>;
    async fn shard_stat(&self, id: usize) -> Result<Option<ShardStat>, BackendError>;
    async fn list_players(&self, prefix: &str, limit: usize) -> Result<PlayerList, BackendError>;
    async fn player_meta(&self, uid: &str) -> Result<Option<PlayerMeta>, BackendError>;
    async fn read_partition(
        &self, uid: &str, key: &str, now: i64, trace_id: Option<&str>,
    ) -> Result<PartitionRead, BackendError>;
    async fn stronghold_admin(
        &self,
        now: i64,
        command: dtnext_ops::stronghold::Command,
    ) -> dtnext_ops::stronghold::Result;

    async fn stronghold_save(
        &self, uid: &str, now: i64, phase_now: i64, edit: Option<dtnext_ops::stronghold::SaveEdit>,
        request_id: &str,
    ) -> dtnext_ops::stronghold::SaveResult {
        let _ = (uid, now, phase_now, edit, request_id);
        Err(dtnext_ops::stronghold::SaveError::Unavailable)
    }

    async fn operator_gold(
        &self,
        uid: &str,
        edit: dtnext_ops::gold::GoldEdit,
        request_id: &str,
    ) -> dtnext_ops::gold::GoldResult;

    /// Read and manipulate the social graph through the game's existing state machine.
    async fn friend_list(&self, uid: &str) -> Result<Option<serde_json::Value>, BackendError>;
    async fn friend_edit(
        &self, uid: &str, clock: dtnext_config::clock::Clock, operation: &serde_json::Value,
    ) -> Result<Result<(), String>, BackendError>;

    async fn read_replay(&self, uid: &str, stage_id: &str) -> Result<Option<String>, BackendError>;

    async fn edit_squad(
        &self,
        uid: &str,
        now: i64,
        squad_id: i64,
        edit: dtnext_ops::squad::EditSquad,
    ) -> dtnext_ops::squad::EditResult;

    async fn earned_progress(
        &self, uid: &str, now: i64, input: Option<dtnext_ops::earned_progress::Claim>,
    ) -> dtnext_ops::earned_progress::Result {
        let _ = (uid, now, input);
        Err(dtnext_ops::earned_progress::Error::Unavailable)
    }

    async fn edit_building_room(
        &self, uid: &str, now: i64, edit: dtnext_ops::building_room::EditRoom,
    ) -> dtnext_ops::building_room::EditResult {
        let _ = (uid, now, edit);
        Err(dtnext_ops::building_room::EditError::Unavailable)
    }

    async fn building_fast_forward(
        &self,
        uid: &str,
        now: i64,
        edit: dtnext_ops::building::FastForward,
    ) -> dtnext_ops::building::FastForwardResult;

    async fn operator_backup(
        &self,
        uid: &str,
        now: i64,
        operation: dtnext_ops::backup::BackupOperation,
        request_id: &str,
    ) -> dtnext_ops::backup::BackupResult;

    async fn operator_mail(
        &self,
        uid: &str,
        now: i64,
        operation: dtnext_ops::mail::MailOperation,
        request_id: &str,
    ) -> dtnext_ops::mail::MailResult;

    async fn import_save(
        &self,
        uid: &str,
        body: bytes::Bytes,
        mode: SaveImportMode,
    ) -> Result<SaveImport, SaveImportError>;

    async fn capture_list(&self, query: CaptureQuery) -> CapturePage<CaptureSummary>;
    async fn capture_export(&self) -> CapturePage<CaptureRecord>;
    async fn capture_get(&self, seq: u64) -> Option<CaptureRecord>;
    async fn capture_clear(&self) -> usize;
    async fn capture_ingest(&self, batch: CaptureIngest) -> usize;
}
