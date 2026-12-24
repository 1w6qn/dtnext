pub use dtnext_ops::capture::{CaptureIngest, CaptureIngestItem};
use dtnext_ops::capture::{CapturePage, CaptureQuery, CaptureRecord, CaptureSummary};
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

/// Queue admission and receipt are transport outcomes, not gameplay rejections.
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

// 每个命令在入队前区分只读/预览与实际提交；业务结果由所属分片决定。
#[macro_export]
macro_rules! player_edits {
    ($emit:ident) => {
        $emit! {
            edit_save(now: i64, key: &str, edit: Option<dtnext_ops::save_edit::Edit>, request_id: &str)
                -> dtnext_ops::save_edit::EditResult => EditSave, edit.as_ref().is_some_and(|edit| edit.apply);
            operator_gold(edit: dtnext_ops::gold::GoldEdit, request_id: &str)
                -> dtnext_ops::gold::GoldResult => OperatorGold, edit.expected.is_some();
            edit_squad(now: i64, squad_id: i64, edit: dtnext_ops::squad::EditSquad)
                -> dtnext_ops::squad::EditResult => EditSquad, true;
            edit_building_room(now: i64, edit: dtnext_ops::building_room::EditRoom)
                -> dtnext_ops::building_room::EditResult => EditBuildingRoom, true;
            building_fast_forward(now: i64, edit: dtnext_ops::building::FastForward)
                -> dtnext_ops::building::FastForwardResult => BuildingFastForward, edit.expected_serial.is_some();
            operator_backup(now: i64, operation: dtnext_ops::backup::BackupOperation, request_id: &str)
                -> dtnext_ops::backup::BackupResult => OperatorBackup, !matches!(&operation, dtnext_ops::backup::BackupOperation::List | dtnext_ops::backup::BackupOperation::Write(dtnext_ops::backup::BackupAction::Preview { .. }));
            operator_mail(now: i64, operation: dtnext_ops::mail::MailOperation, request_id: &str)
                -> dtnext_ops::mail::MailResult => OperatorMail, !matches!(&operation, dtnext_ops::mail::MailOperation::List { .. } | dtnext_ops::mail::MailOperation::Templates | dtnext_ops::mail::MailOperation::Preview(_));
        }
    };
}

macro_rules! declare_edits {
    ($($name:ident($($arg:ident: $ty:ty),+) -> $result:ty => $variant:ident, $writes:expr;)+) => {
        $(async fn $name(&self, uid: &str, $($arg: $ty),+) -> ControlReply<$result>;)+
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
        &self,
        uid: &str,
        key: &str,
        now: i64,
        trace_id: Option<&str>,
    ) -> Result<PartitionRead, BackendError>;
    async fn stronghold_admin(
        &self,
        now: i64,
        command: dtnext_ops::stronghold::Command,
    ) -> ControlReply<dtnext_ops::stronghold::Result>;

    async fn stronghold_save(
        &self,
        uid: &str,
        now: i64,
        phase_now: i64,
        edit: Option<dtnext_ops::stronghold::SaveEdit>,
        request_id: &str,
    ) -> ControlReply<dtnext_ops::stronghold::SaveResult>;

    async fn friend_list(&self, uid: &str) -> Result<Option<serde_json::Value>, BackendError>;
    async fn friend_edit(
        &self,
        uid: &str,
        clock: dtnext_config::clock::Clock,
        operation: &serde_json::Value,
    ) -> ControlReply<Result<(), String>>;

    async fn read_replay(&self, uid: &str, stage_id: &str) -> Result<Option<String>, BackendError>;

    async fn earned_progress(
        &self,
        uid: &str,
        now: i64,
        input: Option<dtnext_ops::earned_progress::Claim>,
    ) -> ControlReply<dtnext_ops::earned_progress::Result>;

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
