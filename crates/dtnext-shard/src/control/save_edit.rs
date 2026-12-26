use crate::{
    partition_wal, persist, validate_control_token, PlayerState, ShardResult, ShardWorker,
};
use dtnext_data::Package;
use dtnext_ops::save_edit::{Edit, EditError, EditResult, RepairAction};
use dtnext_state::EXT_PARTITION;
use dtnext_store::wal::AppendDurability;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use EditError::{Conflict, Invalid, Missing, Storage};

mod run;
mod welcome;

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

struct SavePartition<'a> {
    uid: &'a str,
    key: &'a str,
    now: i64,
    request_id: &'a str,
    package: Option<&'a Package>,
    current: Value,
    before: String,
}

enum SaveWrite {
    Partition(Value),
    Run(PlayerState),
}

impl ShardWorker {
    pub(super) fn control_edit_save(
        &mut self,
        uid: &str,
        now: i64,
        key: &str,
        edit: Option<Edit>,
        request_id: &str,
    ) -> EditResult {
        if validate_control_token(uid, "uid").is_err()
            || uid.chars().any(char::is_control)
            || validate_control_token(key, "key").is_err()
            || key.chars().any(char::is_control)
            || key == EXT_PARTITION
        {
            return Err(Invalid("玩家 UID 或存档分区无效".into()));
        }
        if !self.known_player(uid).map_err(storage)? {
            return Err(Missing);
        }
        let package = self.resources.package.clone();
        let player = self.player_mut(uid).map_err(storage)?;
        let mut bytes = Vec::new();
        if !player.player.append_partition_json(key, &mut bytes) {
            return Err(Missing);
        }
        let current: Value = dtnext_json::from_slice(&bytes).map_err(storage)?;
        let before = guard(uid, key, &current)?;
        let partition = SavePartition {
            uid,
            key,
            now,
            request_id,
            package: package.as_deref(),
            current,
            before,
        };
        let Some(edit) = edit else {
            return Ok(partition.view(&mut player.player));
        };
        if let Some(RepairAction::WelcomeGuide {
            source_uid,
            preview,
        }) = &edit.repair
        {
            return partition.repair_guide(self, &edit, source_uid, preview.as_deref());
        }
        partition.edit(self, edit)
    }

    fn require_edit_wal(&self) -> Result<(), EditError> {
        if !self.store.as_ref().is_some_and(|store| store.wal_usable()) {
            return Err(Storage);
        }
        Ok(())
    }

    fn commit_save_edit(
        &mut self,
        uid: &str,
        now: i64,
        change: impl FnOnce(&mut PlayerState) -> ShardResult<()>,
    ) -> ShardResult<()> {
        self.commit_required_request(
            uid,
            now,
            persist::OP_OPERATOR_EDIT_SAVE,
            AppendDurability::Sync,
            "存档持久化不可用",
            |staged, _| change(&mut staged.player),
        )?;
        self.players
            .get_mut(uid)
            .expect("edited player is resident")
            .clear_derived_caches();
        Ok(())
    }
}

impl SavePartition<'_> {
    fn view(self, player: &mut PlayerState) -> Value {
        let Self {
            uid,
            key,
            now,
            package,
            current,
            before,
            ..
        } = self;
        let mut result = json!({"uid":uid, "key":key, "guard":before});
        if key == "rlv2" {
            let run = &current["current"];
            let theme = run["game"]["theme"].as_str().filter(|s| !s.is_empty());
            if let (Some(theme), Some(pkg)) = (theme, package) {
                result["runCatalog"] =
                    dtnext_rules::rlv2::edit::catalog(player, pkg, theme, run, now);
            }
        }
        result["value"] = current;
        result
    }

    fn validate(&self, player: &mut PlayerState, data: &Value) -> Result<(), EditError> {
        dtnext_rules::save_edit::validate(
            self.package,
            player,
            self.now,
            self.uid,
            self.key,
            &self.current,
            data,
        )
        .map_err(|err| Invalid(format!("{err:#}")))
    }

    fn edit(self, worker: &mut ShardWorker, edit: Edit) -> EditResult {
        let Self {
            uid,
            key,
            now,
            request_id,
            ..
        } = self;
        if edit.expected != self.before {
            return Err(Conflict);
        }
        worker.require_edit_wal()?;
        let run = key == "rlv2"
            && (edit.run_action.is_some() || self.current["current"] != edit.value["current"]);
        if !run && (edit.run_action.is_some() || edit.run_preview.is_some()) {
            return Err(Invalid("局内编辑仅适用于进行中的集成战略".into()));
        }
        let player = &mut worker.players.get_mut(uid).expect("loaded player").player;
        let value_changed = self.current != edit.value;
        if value_changed {
            if !dtnext_json::fits_depth(&edit.value, partition_wal::PARTITION_DEPTH) {
                return Err(Invalid("分区内容嵌套过深".into()));
            }
            self.validate(player, &edit.value)?;
        }
        let apply = edit.apply;
        let mut result = json!({"uid":uid, "key":key, "applied":apply});
        let pending = if run {
            self.stage_run(player, edit, value_changed, &mut result)?
        } else if apply && value_changed {
            Some((guard(uid, key, &edit.value)?, SaveWrite::Partition(edit.value)))
        } else {
            None
        };
        let before = self.before;
        let revision = if let Some((after, write)) = pending {
            worker
                .commit_save_edit(uid, now, |staged| match write {
                    SaveWrite::Partition(value) => staged
                        .import_partition_with_delta(key, value)
                        .map_err(crate::anyhow_to_shard),
                    SaveWrite::Run(candidate) => {
                        *staged = candidate;
                        Ok(())
                    }
                })
                .map_err(|err| {
                    tracing::warn!(
                        uid,
                        key,
                        request_id,
                        status = err.status,
                        "commit operator save failed"
                    );
                    Storage
                })?;

            tracing::info!(uid, key, request_id, %before, %after, "operator save updated");
            after
        } else {
            before
        };
        result["changed"] = Value::Bool(run || value_changed);
        result["guard"] = Value::String(revision);
        Ok(result)
    }
}
