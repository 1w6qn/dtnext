use dtnext_ops::capture::{CapturePage, CaptureQuery, CaptureRecord, CaptureSummary};
pub use dtnext_ops::capture::{CaptureIngest, CaptureIngestItem};
pub use dtnext_ops::control::{
    PartitionRead, PlayerList, PlayerListEntry, PlayerMeta, SaveImport, SaveImportMode, ShardStat,
};
use std::fmt;

#[derive(Debug, Clone)]
pub struct BackendError(pub String);

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

pub enum SaveImportError {
    Invalid(&'static str),
    Conflict(&'static str),
    OutcomeUnknown,
    Unavailable(BackendError),
}

// 直接发给玩家所属分片的操作。各领域保留自己的投递失败结果。
#[macro_export]
macro_rules! player_edits {
    ($emit:ident) => {
        $emit! {
            edit_save(now: i64, key: &str, edit: Option<dtnext_ops::save_edit::Edit>, request_id: &str)
                -> dtnext_ops::save_edit::EditResult => EditSave, dtnext_ops::save_edit::EditError::Storage;
            operator_gold(edit: dtnext_ops::gold::GoldEdit, request_id: &str)
                -> dtnext_ops::gold::GoldResult => OperatorGold, dtnext_ops::gold::GoldError::Storage;
            edit_squad(now: i64, squad_id: i64, edit: dtnext_ops::squad::EditSquad)
                -> dtnext_ops::squad::EditResult => EditSquad, dtnext_ops::squad::EditError::Unavailable;
            edit_building_room(now: i64, edit: dtnext_ops::building_room::EditRoom)
                -> dtnext_ops::building_room::EditResult => EditBuildingRoom, dtnext_ops::building_room::EditError::Unavailable;
            building_fast_forward(now: i64, edit: dtnext_ops::building::FastForward)
                -> dtnext_ops::building::FastForwardResult => BuildingFastForward, dtnext_ops::building::FastForwardError::Unavailable;
            operator_backup(now: i64, operation: dtnext_ops::backup::BackupOperation, request_id: &str)
                -> dtnext_ops::backup::BackupResult => OperatorBackup, dtnext_ops::backup::BackupError::Storage;
            operator_mail(now: i64, operation: dtnext_ops::mail::MailOperation, request_id: &str)
                -> dtnext_ops::mail::MailResult => OperatorMail, dtnext_ops::mail::MailError::Unavailable;
        }
    };
}

macro_rules! declare_edits {
    ($($name:ident($($arg:ident: $ty:ty),+) -> $result:ty => $variant:ident, $failure:path;)+) => {
        $(async fn $name(&self, uid: &str, $($arg: $ty),+) -> $result;)+
    };
}

#[allow(async_fn_in_trait)]
pub trait Backend: Send + Sync {
    player_edits!(declare_edits);

    fn shard_count(&self) -> usize;
    async fn shard_stats(&self) -> Result<Vec<ShardStat>, BackendError>;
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
    ) -> dtnext_ops::stronghold::SaveResult;

    async fn friend_list(&self, uid: &str) -> Result<Option<serde_json::Value>, BackendError>;
    async fn friend_edit(
        &self, uid: &str, clock: dtnext_config::clock::Clock, operation: &serde_json::Value,
    ) -> Result<Result<(), String>, BackendError>;

    async fn read_replay(&self, uid: &str, stage_id: &str) -> Result<Option<String>, BackendError>;

    async fn earned_progress(
        &self, uid: &str, now: i64, input: Option<dtnext_ops::earned_progress::Claim>,
    ) -> dtnext_ops::earned_progress::Result;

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
