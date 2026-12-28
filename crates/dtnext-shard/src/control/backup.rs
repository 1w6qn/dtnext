//! 玩家备份保存在所属分片的 aux 中，不暴露内部存档或使用路径作为备份 ID。

use crate::{PlayerState, ShardWorker};
use dtnext_ops::backup::{BackupAction, BackupError, BackupOperation, BackupResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use BackupError::{Conflict, Invalid, Missing};

mod restore;

const MAX_BACKUPS: usize = 8;
const MAX_SAVE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Backup {
    id: String,
    label: String,
    created_at: i64,
    size: usize,
    rescue: bool,
    package_hash: Option<String>,
    checksum: String,
}

fn storage(error: impl std::fmt::Display) -> BackupError {
    tracing::warn!(%error, "operator player backup storage failed");
    BackupError::Storage
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, BackupError> {
    serde_json::to_vec(value).map_err(storage)
}

struct PlayerBackups<'a> {
    uid: &'a str,
    now: i64,
    request_id: &'a str,
    index_key: String,
    entries: Vec<Backup>,
    package_hash: Option<String>,
}

fn validate_id(id: &str) -> Result<(), BackupError> {
    if id.len() != 32
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(BackupError::Invalid("备份 ID 无效"));
    }
    Ok(())
}

impl ShardWorker {
    pub(super) fn control_operator_backup(
        &mut self,
        uid: &str,
        now: i64,
        op: BackupOperation,
        request_id: &str,
    ) -> BackupResult {
        if uid.trim().is_empty() || uid.chars().count() > 64 || uid.chars().any(char::is_control) {
            return Err(Invalid("目标 UID 无效"));
        }
        if !self.known_player(uid).map_err(storage)? {
            return Err(Missing("目标玩家不存在"));
        }
        let package_hash = self
            .resources
            .package
            .as_ref()
            .map(|p| p.content_hash.clone());
        let index_key = format!("ops-backup-index:{uid}");
        let store = self.store.as_ref().ok_or(BackupError::Storage)?;
        let entries: Vec<Backup> = match store.aux_get(&index_key).map_err(storage)? {
            Some(raw) => dtnext_json::from_slice(&raw).map_err(storage)?,
            None => Vec::new(),
        };
        let backups = PlayerBackups {
            uid,
            now,
            request_id,
            index_key,
            entries,
            package_hash,
        };
        let action = match op {
            BackupOperation::List => {
                return Ok(json!({
                    "entries":backups.entries,"limit":MAX_BACKUPS,"currentPackageHash":backups.package_hash
                }))
            }
            BackupOperation::Write(action) => action,
        };
        match action {
            BackupAction::Create { id, label } => backups.create(self, &id, &label),
            BackupAction::Delete { id } => backups.delete(self, &id),
            BackupAction::Preview { id } => backups.restore(self, &id, None),
            BackupAction::Restore { id, guard } => backups.restore(self, &id, Some(&guard)),
        }
    }

    fn live_snapshot(&mut self, uid: &str) -> Result<Vec<u8>, BackupError> {
        let mut state = self.player_mut(uid).map_err(storage)?.player.fork();
        let raw = state.storage_bytes();
        if raw.len() > MAX_SAVE_BYTES {
            return Err(Conflict("玩家存档超过 8 MiB 备份上限"));
        }
        Ok(raw)
    }
}

impl PlayerBackups<'_> {
    fn snapshot_key(&self, id: &str) -> String {
        let uid = self.uid;
        format!("ops-backup:{id}:{uid}")
    }

    fn prepend(&mut self, id: &str, label: &str, raw: &[u8], rescue: bool) {
        self.entries.insert(
            0,
            Backup {
                id: id.to_owned(),
                label: label.to_owned(),
                created_at: self.now,
                size: raw.len(),
                rescue,
                package_hash: self.package_hash.clone(),
                checksum: format!("{:x}", Sha256::digest(raw)),
            },
        );
    }

    fn create(mut self, worker: &mut ShardWorker, id: &str, label: &str) -> BackupResult {
        validate_id(id)?;
        let label = label.trim();
        if label.chars().count() > 60 || label.chars().any(char::is_control) {
            return Err(Invalid("备注最多 60 个字符且不能有控制字符"));
        }
        if let Some(existing) = self.entries.iter().find(|entry| entry.id == id) {
            if existing.rescue || existing.label != label {
                return Err(Conflict("该备份 ID 已被使用"));
            }
            return Ok(json!({"backup":existing,"alreadyCreated":true}));
        }
        if self.entries.len() >= MAX_BACKUPS {
            return Err(Conflict("备份位已满，请先删除不再需要的备份"));
        }
        let raw = worker.live_snapshot(self.uid)?;
        self.prepend(id, label, &raw, false);
        let snapshot_key = self.snapshot_key(id);
        worker
            .store
            .as_mut()
            .ok_or(BackupError::Storage)?
            .commit_aux_only(
                self.uid,
                crate::commit::PlayerWrite::joint(self.now, crate::persist::OP_OPERATOR_BACKUP)
                    .with_rows([
                        (self.index_key, encode(&self.entries)?),
                        (snapshot_key, raw),
                    ], "保存备份需要分片持久化"),
            )
            .map_err(storage)?;
        tracing::info!(
            uid = self.uid,
            backup_id = id,
            request_id = self.request_id,
            "operator backup created"
        );
        Ok(json!({"backup":self.entries[0],"alreadyCreated":false}))
    }

    fn delete(mut self, worker: &mut ShardWorker, id: &str) -> BackupResult {
        validate_id(id)?;
        let Some(pos) = self.entries.iter().position(|entry| entry.id == id) else {
            return Err(Missing("备份不存在"));
        };
        self.entries.remove(pos);
        let snapshot_key = self.snapshot_key(id);
        worker
            .store
            .as_mut()
            .ok_or(BackupError::Storage)?
            .commit_aux_only(
                self.uid,
                crate::commit::PlayerWrite::joint(self.now, crate::persist::OP_OPERATOR_BACKUP)
                    .with_rows([(self.index_key, encode(&self.entries)?)], "删除备份需要分片持久化")
                    .without_row(snapshot_key),
            )
            .map_err(storage)?;
        tracing::info!(
            uid = self.uid,
            backup_id = id,
            request_id = self.request_id,
            "operator backup deleted"
        );
        Ok(json!({"id":id}))
    }
}
