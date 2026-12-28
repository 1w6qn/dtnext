pub use dtnext_ops::capture::{CaptureIngest, CaptureIngestItem};
use dtnext_ops::capture::{CapturePage, CaptureQuery, CaptureRecord, CaptureSummary};
pub use dtnext_ops::control::{
    PartitionRead, PlayerList, PlayerListEntry, PlayerMeta, SaveImport, SaveImportMode, ShardStat,
};
use dtnext_ops::{earned_progress, stronghold};
use std::fmt;

#[derive(Debug, Clone)]
pub struct BackendError(pub String);

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

pub type BackendResult<T> = Result<T, BackendError>;

/// 区分未入队与已入队但结果未知，业务拒绝由分片的返回值表示。
pub enum ControlError {
    Unavailable,
    NotAdmitted,
    OutcomeUnknown,
}

pub type ControlReply<T> = Result<T, ControlError>;

pub enum SaveImportError {
    Invalid(&'static str),
    Conflict(&'static str),
    OutcomeUnknown,
    Unavailable(BackendError),
}

macro_rules! declare_edits {
    ($(
        $(mod $module:ident;)?
        fn $name:ident($($arg:ident: $ty:ty $(=> $owned:ty)?),+)
            -> $result:ty => $variant:ident, $handler:ident, $writes:expr;
    )+) => {
        $(async fn $name(&self, uid: &str, $($arg: $ty),+) -> ControlReply<$result>;)+
    };
}

#[allow(async_fn_in_trait)]
pub trait Backend: Send + Sync {
    dtnext_ops::player_edits!(declare_edits);

    fn shard_count(&self) -> usize;
    async fn shard_stats(&self) -> BackendResult<Vec<ShardStat>>;
    async fn shard_stat(&self, id: usize) -> BackendResult<Option<ShardStat>>;
    async fn list_players(&self, prefix: &str, limit: usize) -> BackendResult<PlayerList>;
    async fn player_meta(&self, uid: &str) -> BackendResult<Option<PlayerMeta>>;
    async fn timeline(
        &self,
        uid: &str,
        query: dtnext_ops::control::TimelineQuery,
    ) -> BackendResult<dtnext_ops::control::TimelineResult>;
    async fn read_partition(
        &self,
        uid: &str,
        key: &str,
        now: i64,
        trace_id: Option<&str>,
    ) -> BackendResult<PartitionRead>;
    async fn stronghold_admin(
        &self,
        now: i64,
        command: stronghold::Command,
    ) -> ControlReply<stronghold::Result>;

    async fn stronghold_save(
        &self,
        uid: &str,
        now: i64,
        phase_now: i64,
        edit: Option<stronghold::SaveEdit>,
        request_id: &str,
    ) -> ControlReply<stronghold::SaveResult>;

    async fn friend_list(&self, uid: &str) -> BackendResult<Option<serde_json::Value>>;
    async fn friend_edit(
        &self,
        uid: &str,
        clock: dtnext_config::clock::Clock,
        operation: &serde_json::Value,
    ) -> ControlReply<Result<(), String>>;

    async fn read_replay(&self, uid: &str, stage_id: &str) -> BackendResult<Option<String>>;

    async fn earned_progress(
        &self,
        uid: &str,
        now: i64,
        input: Option<earned_progress::Claim>,
    ) -> ControlReply<earned_progress::Result>;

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
