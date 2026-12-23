use crate::{partition_wal, persist, validate_control_token, ShardWorker};
use dtnext_ops::save_edit::{Edit, EditError, EditResult};
use dtnext_state::EXT_PARTITION;
use dtnext_store::wal::AppendDurability;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn storage(error: impl std::fmt::Display) -> EditError {
    tracing::warn!(%error, "operator save storage failed");
    EditError::Storage
}

fn guard(uid: &str, key: &str, value: &Value) -> Result<String, EditError> {
    // 分区逐出、恢复后键序可能变化。
    let mut sorted = value.clone();
    sorted.sort_all_objects();
    let bytes = serde_json::to_vec(&(uid, key, sorted)).map_err(storage)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

impl ShardWorker {
    pub(super) fn control_edit_save(
        &mut self, uid: &str, now: i64, key: &str, edit: Option<Edit>, request_id: &str,
    ) -> EditResult {
        use EditError::{Conflict, Invalid, Missing, Storage};
        if validate_control_token(uid, "uid").is_err() || uid.chars().any(char::is_control)
            || validate_control_token(key, "key").is_err() || key.chars().any(char::is_control)
            || key == EXT_PARTITION
        {
            return Err(Invalid("玩家 UID 或存档分区无效".into()));
        }
        if !self.known_player(uid).map_err(storage)? {
            return Err(Missing);
        }
        let player = self.player_mut(uid).map_err(storage)?;
        let mut bytes = Vec::new();
        if !player.player.append_partition_json(key, &mut bytes) {
            return Err(Missing);
        }
        let current: Value = dtnext_json::from_slice(&bytes).map_err(storage)?;
        let before = guard(uid, key, &current)?;
        let Some(Edit { expected, value, apply }) = edit else {
            let mut result = json!({"uid":uid, "key":key, "guard":before});
            result["value"] = current;
            return Ok(result);
        };
        if expected != before {
            return Err(Conflict);
        }
        if !self.store.as_ref().is_some_and(|store| store.wal_usable()) {
            return Err(Storage);
        }
        let changed = current != value;
        if changed {
            if !dtnext_json::fits_depth(&value, partition_wal::PARTITION_DEPTH) {
                return Err(Invalid("分区内容嵌套过深".into()));
            }
            let player = &mut self.players.get_mut(uid).expect("loaded player").player;
            dtnext_rules::save_edit::validate(self.resources.package.as_deref(), player, now, uid, key, &current, &value)
                .map_err(|err| Invalid(format!("{err:#}")))?;
        }
        let revision = if changed && apply {
            let after = guard(uid, key, &value)?;
            self.commit_required_request(
                uid, now, persist::OP_OPERATOR_EDIT_SAVE, AppendDurability::Sync, "存档持久化不可用",
                |staged, _| staged.player.import_partition_with_delta(key, value).map_err(crate::anyhow_to_shard),
            ).map_err(|err| {
                tracing::warn!(uid, key, request_id, status = err.status, "commit operator save failed");
                Storage
            })?;
            self.players.get_mut(uid).expect("edited player is resident").clear_derived_caches();
            tracing::info!(uid, key, request_id, %before, %after, "operator save updated");
            after
        } else {
            before
        };
        Ok(json!({"uid":uid, "key":key, "applied":apply, "changed":changed, "guard":revision}))
    }
}
