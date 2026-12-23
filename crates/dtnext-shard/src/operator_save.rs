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
        let package = self.resources.package.clone();
        let player = self.player_mut(uid).map_err(storage)?;
        let mut bytes = Vec::new();
        if !player.player.append_partition_json(key, &mut bytes) {
            return Err(Missing);
        }
        let current: Value = dtnext_json::from_slice(&bytes).map_err(storage)?;
        let before = guard(uid, key, &current)?;
        let Some(Edit { expected, mut value, apply, run_action, run_preview }) = edit else {
            let mut result = json!({"uid":uid, "key":key, "guard":before});
            if key == "rlv2" && !current["current"]["record"]["brief"].is_object() {
                let theme = current["current"]["game"]["theme"].as_str().filter(|s| !s.is_empty());
                if let (Some(theme), Some(pkg)) = (theme, package.as_deref()) {
                    result["runCatalog"] = dtnext_rules::rlv2::edit::catalog(&mut player.player, pkg, theme, now);
                }
            }
            result["value"] = current;
            return Ok(result);
        };
        if expected != before {
            return Err(Conflict);
        }
        if !self.store.as_ref().is_some_and(|store| store.wal_usable()) {
            return Err(Storage);
        }
        let run = key == "rlv2" && (run_action.is_some() || current["current"] != value["current"]);
        if !run && (run_action.is_some() || run_preview.is_some()) {
            return Err(Invalid("局内编辑仅适用于进行中的集成战略".into()));
        }
        let player = &mut self.players.get_mut(uid).expect("loaded player").player;
        let validate = |player: &mut dtnext_state::PlayerState, data: &Value| {
            dtnext_rules::save_edit::validate(package.as_deref(), player, now, uid, key, &current, data)
                .map_err(|err| Invalid(format!("{err:#}")))
        };
        if current != value {
            if !dtnext_json::fits_depth(&value, partition_wal::PARTITION_DEPTH) {
                return Err(Invalid("分区内容嵌套过深".into()));
            }
            validate(player, &value)?;
        }
        let mut result = json!({"uid":uid, "key":key, "applied":apply});
        let mut candidate = None;
        if run {
            let pkg = package.as_deref().ok_or_else(|| Invalid("未加载集成战略内容包".into()))?;
            let at = match (apply, &run_preview) {
                (true, Some(preview)) if preview.at <= now => preview.at,
                (true, None) if run_action.is_none() => now,
                (false, None) => now,
                _ => return Err(Invalid("请先重新预览局内修改".into())),
            };
            let mut staged = player.fork();
            if current != value {
                dtnext_rules::rlv2::edit::normalize(&mut staged, pkg, &current["current"], &mut value["current"])
                    .map_err(|e| Invalid(e.to_string()))?;
                staged.import_partition_with_delta(key, value).map_err(storage)?;
            }
            if let Some(action) = &run_action {
                dtnext_rules::rlv2::edit::apply(&mut staged, pkg, at, action).map_err(|e| Invalid(e.to_string()))?;
            }
            value = staged.get(&[key]).ok_or(Missing)?;
            validate(player, &value)?;
            if current == value {
                return Err(Invalid("本次操作未产生局内变化".into()));
            }
            // 用相同业务时间重算，并核对节点真值等不会下发给控制台的关联变更。
            let hidden = staged.get(&[EXT_PARTITION, "rlv2"]).unwrap_or_default();
            let proof = guard(uid, key, &json!([at, guard(uid, key, &value)?, guard(uid, key, &hidden)?]))?;
            if let Some(preview) = run_preview {
                if preview.result != proof { return Err(Conflict); }
            } else if !apply {
                result["value"] = value.clone();
                result["runPreview"] = json!({"at":at, "result":proof});
            }
            candidate = Some(staged);
        }
        let changed = current != value;
        let revision = if changed && apply {
            let after = guard(uid, key, &value)?;
            self.commit_required_request(
                uid, now, persist::OP_OPERATOR_EDIT_SAVE, AppendDurability::Sync, "存档持久化不可用",
                |staged, _| {
                    if let Some(candidate) = candidate {
                        staged.player = candidate;
                        Ok(())
                    } else {
                        staged.player.import_partition_with_delta(key, value).map_err(crate::anyhow_to_shard)
                    }
                },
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
        result["changed"] = json!(changed);
        result["guard"] = json!(revision);
        Ok(result)
    }
}
