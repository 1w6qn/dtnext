use crate::{ShardWorker, partition_wal, persist, validate_control_token};
use dtnext_ops::control::OfficialSource;
use dtnext_ops::save_edit::{Edit, EditError, EditResult, RepairAction};
use dtnext_state::EXT_PARTITION;
use dtnext_store::wal::AppendDurability;
use serde_json::{Value, json};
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
        &mut self,
        uid: &str,
        now: i64,
        key: &str,
        edit: Option<Edit>,
        request_id: &str,
    ) -> EditResult {
        use EditError::{Conflict, Invalid, Missing, Storage};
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
        let Some(Edit {
            expected,
            mut value,
            apply,
            run_action,
            run_preview,
            repair,
        }) = edit
        else {
            let mut result = json!({"uid":uid, "key":key, "guard":before});
            if key == "rlv2" && !current["current"]["record"]["brief"].is_object() {
                let theme = current["current"]["game"]["theme"]
                    .as_str()
                    .filter(|s| !s.is_empty());
                if let (Some(theme), Some(pkg)) = (theme, package.as_deref()) {
                    result["runCatalog"] =
                        dtnext_rules::rlv2::edit::catalog(&mut player.player, pkg, theme, now);
                }
            }
            result["value"] = current;
            return Ok(result);
        };
        if let Some(RepairAction::WelcomeGuide {
            source_uid,
            preview,
        }) = repair
        {
            if key != "mission"
                || !value.is_null()
                || run_action.is_some()
                || run_preview.is_some()
                || apply != preview.is_some()
            {
                return Err(Invalid(
                    "见习迁移必须单独预览并确认，不接受其他存档编辑".into(),
                ));
            }
            if (apply || !expected.is_empty()) && expected != before {
                return Err(Conflict);
            }
            let package = package
                .as_deref()
                .ok_or_else(|| Invalid("未加载见习任务内容包".into()))?;
            return self.control_repair_welcome_guide(
                uid, now, package, source_uid, before, apply, preview, request_id,
            );
        }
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
            dtnext_rules::save_edit::validate(
                package.as_deref(),
                player,
                now,
                uid,
                key,
                &current,
                data,
            )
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
            let pkg = package
                .as_deref()
                .ok_or_else(|| Invalid("未加载集成战略内容包".into()))?;
            let at = match (apply, &run_preview) {
                (true, Some(preview)) if preview.at <= now => preview.at,
                (true, None) if run_action.is_none() => now,
                (false, None) => now,
                _ => return Err(Invalid("请先重新预览局内修改".into())),
            };
            let mut staged = player.fork();
            if current != value {
                dtnext_rules::rlv2::edit::normalize(
                    &mut staged,
                    pkg,
                    &current["current"],
                    &mut value["current"],
                )
                .map_err(|e| Invalid(e.to_string()))?;
                staged
                    .import_partition_with_delta(key, value)
                    .map_err(storage)?;
            }
            if let Some(action) = &run_action {
                dtnext_rules::rlv2::edit::apply(&mut staged, pkg, at, action)
                    .map_err(|e| Invalid(e.to_string()))?;
            }
            value = staged.get(&[key]).ok_or(Missing)?;
            validate(player, &value)?;
            if current == value {
                return Err(Invalid("本次操作未产生局内变化".into()));
            }
            // 用相同业务时间重算，并核对节点真值等不会下发给控制台的关联变更。
            let hidden = staged.get(&[EXT_PARTITION, "rlv2"]).unwrap_or_default();
            let proof = guard(
                uid,
                key,
                &json!([at, guard(uid, key, &value)?, guard(uid, key, &hidden)?]),
            )?;
            if let Some(preview) = run_preview {
                if preview.result != proof {
                    return Err(Conflict);
                }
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
                uid,
                now,
                persist::OP_OPERATOR_EDIT_SAVE,
                AppendDurability::Sync,
                "存档持久化不可用",
                |staged, _| {
                    if let Some(candidate) = candidate {
                        staged.player = candidate;
                        Ok(())
                    } else {
                        staged
                            .player
                            .import_partition_with_delta(key, value)
                            .map_err(crate::anyhow_to_shard)
                    }
                },
            )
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
            self.players
                .get_mut(uid)
                .expect("edited player is resident")
                .clear_derived_caches();
            tracing::info!(uid, key, request_id, %before, %after, "operator save updated");
            after
        } else {
            before
        };
        result["changed"] = json!(changed);
        result["guard"] = json!(revision);
        Ok(result)
    }

    fn control_repair_welcome_guide(
        &mut self,
        uid: &str,
        now: i64,
        package: &dtnext_data::Package,
        source_uid: String,
        before: String,
        apply: bool,
        preview: Option<String>,
        request_id: &str,
    ) -> EditResult {
        use EditError::{Conflict, Invalid, Missing, Storage};
        if !self.store.as_ref().is_some_and(|store| store.wal_usable()) {
            return Err(Storage);
        }
        let player = &mut self.players.get_mut(uid).expect("loaded player").player;
        let source = player
            .get(&[EXT_PARTITION, "officialImport"])
            .and_then(|value| serde_json::from_value::<OfficialSource>(value).ok())
            .filter(|source| source.valid() && source.uid == source_uid)
            .ok_or_else(|| Invalid("目标不是已确认的同一官服来源存档".into()))?;
        let release = package
            .release
            .as_ref()
            .filter(|release| {
                release.client_version.as_deref() == Some(source.client_version.as_str())
                    && release.res_version.as_deref() == Some(source.res_version.as_str())
            })
            .ok_or_else(|| Invalid("需要与本次官服导入版本一致的已校验内容包".into()))?;
        let old_welcome = player.get(&["openServerV3"]).ok_or(Missing)?;
        let mut candidate = player.fork();
        let details =
            dtnext_rules::open_server::v3::repair_initial_guide(&mut candidate, package, now)
                .map_err(|err| Invalid(err.to_string()))?
                .ok_or_else(|| {
                    if apply {
                        Conflict
                    } else {
                        Invalid(
                            "旧版领取不完整或新版并非未领取的初始形态；为保留真实进度，拒绝修复"
                                .into(),
                        )
                    }
                })?;
        let after = guard(uid, "mission", &candidate.get(&["mission"]).ok_or(Missing)?)?;
        let new_welcome = candidate.get(&["openServerV3"]).ok_or(Missing)?;
        // Bind the proof to the same local and official identity, current resource,
        // both relevant partitions and their calculated post-migration contents.
        // Unrelated gameplay remains on the freshest candidate in this shard turn.
        let proof = guard(
            uid,
            "welcome-guide-repair",
            &json!([
                source,
                release.release_id,
                before,
                guard(uid, "openServerV3", &old_welcome)?,
                after,
                guard(uid, "openServerV3", &new_welcome)?
            ]),
        )?;
        if !apply {
            return Ok(
                json!({"uid":uid,"key":"mission","applied":false,"changed":true,
                "guard":before,"repairPreview":proof,"repair":details}),
            );
        }
        if preview.as_deref() != Some(proof.as_str()) {
            return Err(Conflict);
        }
        self.commit_required_request(
            uid,
            now,
            persist::OP_OPERATOR_EDIT_SAVE,
            AppendDurability::Sync,
            "存档持久化不可用",
            |staged, _| {
                staged.player = candidate;
                Ok(())
            },
        )
        .map_err(|err| {
            tracing::warn!(
                uid,
                request_id,
                status = err.status,
                "welcome guide repair failed"
            );
            Storage
        })?;
        self.players
            .get_mut(uid)
            .expect("edited player is resident")
            .clear_derived_caches();
        tracing::info!(uid, request_id, "completed original guide migration");
        Ok(
            json!({"uid":uid,"key":"mission","applied":true,"changed":true,
            "guard":after,"repair":details}),
        )
    }
}
