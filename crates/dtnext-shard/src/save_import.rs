use anyhow::ensure;
use dtnext_ops::control::{SaveImport, SaveImportMode};
use serde_json::Value;

use crate::{PlayerState, ShardWorker};

pub enum SaveImportError {
    Invalid(&'static str),
    Conflict(&'static str),
    OutcomeUnknown,
    Storage(anyhow::Error),
}

impl From<anyhow::Error> for SaveImportError {
    fn from(err: anyhow::Error) -> Self {
        if err.is::<dtnext_store::wal::CommitOutcomeUnknown>() {
            Self::OutcomeUnknown
        } else {
            Self::Storage(err)
        }
    }
}

const INVALID_SAVE_UID: &str = "目标 UID 必须为 1 至 64 个非控制字符";

fn valid_save_uid(uid: &str) -> bool {
    !uid.is_empty() && uid.chars().count() <= 64 && !uid.chars().any(char::is_control)
}

impl ShardWorker {
    /// Apply a standard template once. Existing accounts always load their persisted state.
    pub(super) fn control_prepare_player_template(
        &mut self,
        uid: &str,
        template: dtnext_rules::SaveTemplate,
        now: i64,
    ) -> anyhow::Result<bool> {
        ensure!(valid_save_uid(uid), INVALID_SAVE_UID);
        ensure!(
            self.store.is_some(),
            "A desktop player template requires persistent storage"
        );
        if self.known_player(uid)? {
            return Ok(false);
        }

        let package = self.resources.package.as_deref();
        let same_release = self.resources.shop_release_match == Some(true);
        let shop = same_release.then_some(self.resources.shop.as_ref());
        let event_shop = same_release.then_some(self.resources.template_shop.as_ref());
        let mut state =
            dtnext_rules::save_template_with_shop_tables(template, package, shop, event_shop, now)?;
        let repaired = dtnext_rules::save_repair::initial_snapshot(&mut state, package, uid)?;
        // Build the same validated receipt as an ordinary import. Only publish
        // its exact materialized candidate after the synchronous WAL append succeeds.
        let snapshot = super::partition_wal::EncodedSnapshot::new(repaired.snapshot)?;
        let candidate = snapshot.player()?;
        self.reserve_template_room()?;
        self.store
            .as_mut()
            .expect("persistent store")
            .append_prepared_template(uid, snapshot)?;
        self.publish_prepared_template(uid, candidate);
        Ok(true)
    }

    /// Explicit operator operation; do not run during regular sync, restart or template creation.
    pub(super) fn control_claim_earned_record_restoration(
        &mut self,
        uid: &str,
        now: i64,
    ) -> anyhow::Result<usize> {
        ensure!(
            uid == "1" && self.store.is_some() && self.known_player(uid)?,
            "Record Restoration catch-up requires an existing persistent local player"
        );
        self.commit_required_request(
            uid,
            now,
            crate::persist::OP_RETRO_TRAIL_REWARD,
            dtnext_store::wal::AppendDurability::Sync,
            "Record Restoration catch-up requires persistent storage",
            |staged, package| {
                let package = package
                    .ok_or_else(|| crate::ShardError::unavailable("Content package unavailable"))?;
                Ok(dtnext_rules::claim_earned_retro_trails(
                    &mut staged.player,
                    package,
                    now,
                )?)
            },
        )
        .map_err(|err| {
            anyhow::anyhow!(
                "Record Restoration catch-up failed ({}): {}",
                err.status,
                String::from_utf8_lossy(&err.body)
            )
        })
    }

    pub(super) fn control_import_save(
        &mut self,
        uid: &str,
        bytes: &[u8],
        mode: SaveImportMode,
    ) -> Result<SaveImport, SaveImportError> {
        use SaveImportError::{Conflict, Invalid};
        let (mut state, mut result) =
            prepare_candidate(uid, bytes, self.resources.package.as_deref())?;
        if self.store.is_none() {
            return Err(anyhow::anyhow!("player import requires persistent storage").into());
        }
        let existed = self.known_player(uid)?;
        result.existed = existed;
        match (mode, existed) {
            (SaveImportMode::Create, true) => {
                return Err(Conflict("目标已有存档，请重新预览后确认覆盖"));
            }
            (SaveImportMode::Replace | SaveImportMode::ReplaceGuarded(_), false) => {
                return Err(Conflict("目标存档不存在，请重新预览后创建"));
            }
            (SaveImportMode::Replace, true) if result.origin.is_some() => {
                return Err(Invalid("官服快照覆盖必须使用差异预览凭据"));
            }
            _ => {}
        }
        if existed {
            self.player_mut(uid)?;
        }
        if mode == SaveImportMode::Preview {
            let previous = self
                .players
                .get_mut(uid)
                .map(|p| snapshot(&mut p.player))
                .transpose()?;
            verify_origin(&result, previous.as_ref())?;
            if result.origin.is_some() {
                if let Some(previous) = previous.as_ref() {
                    dtnext_rules::mail::preserve_local_archive(&mut state, previous)
                        .map_err(|_| Invalid("本地邮件夹记录无法安全合并"))?;
                }
            }
            return preview(&mut state, result, previous);
        }

        let _replacement = self.resources.begin_save_replace(uid).map_err(Conflict)?;
        if let Some(player) = self.players.get_mut(uid) {
            // This comparison and the WAL replacement happen inside the same shard
            // turn. A version counter alone may repeat after reloading/eviction.
            if matches!(mode, SaveImportMode::ReplaceGuarded(_)) || result.origin.is_some() {
                let previous = snapshot(&mut player.player)?;
                verify_origin(&result, Some(&previous))?;
                if let SaveImportMode::ReplaceGuarded(expected) = mode {
                    if expected != guard(&previous)? {
                        return Err(Conflict("本地存档已发生变化，请重新预览后确认"));
                    }
                }
            }
            if result.origin.is_some() {
                let previous = snapshot(&mut player.player)?;
                dtnext_rules::mail::preserve_local_archive(&mut state, &previous)
                    .map_err(|_| Invalid("本地邮件夹记录无法安全合并"))?;
            }
            state.prepare_replacement_delta(&player.player)?;
        }
        self.store
            .as_mut()
            .expect("persistent store")
            .append_save_import(uid, state.storage_bytes(), existed)?;
        self.social_directory.observe_name(
            self.shard_id,
            uid,
            dtnext_rules::social_profile::nickname(&mut state),
        );
        if let Some(player) = self.players.get_mut(uid) {
            player.publish_state(state);
            player.clear_derived_caches();
        }
        tracing::info!(uid, replaced = existed, "imported player save");
        Ok(result)
    }
}

use dtnext_data::Package;
use dtnext_ops::control::{OfficialSource, SaveImportPreview, SaveImportStats};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// Shared validation and normalization for a new desktop slot preview and the
/// actual management import. No state is installed here.
fn prepare_candidate(
    uid: &str,
    bytes: &[u8],
    package: Option<&Package>,
) -> Result<(PlayerState, SaveImport), SaveImportError> {
    use SaveImportError::Invalid;
    if !valid_save_uid(uid) {
        return Err(Invalid(INVALID_SAVE_UID));
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut input: Value = dtnext_json::from_slice(bytes).map_err(|_| Invalid("存档 JSON 无效"))?;
    let mut origin = None;
    let mut supplied_mail_archive = None;
    if input.get("user").is_some() {
        if input
            .get("result")
            .is_some_and(|result| result.as_i64() != Some(0))
        {
            return Err(Invalid("syncData 响应未成功"));
        }
        if let Some(marker) = input.get("officialSnapshot") {
            let source: OfficialSource = serde_json::from_value(marker.clone())
                .map_err(|_| Invalid("官服快照来源信息无效"))?;
            if !source.valid() || input["ok"] != true {
                return Err(Invalid("官服快照未成功读取"));
            }
            origin = Some(source);
            supplied_mail_archive = input
                .get("mailCollection")
                .filter(|value| !value.is_null())
                .cloned();
        }
        input = input["user"].take();
    }
    let save = input
        .as_object_mut()
        .ok_or(Invalid("存档必须包含玩家对象"))?;
    for (partition, key) in [("troop", "chars"), ("dungeon", "stages")] {
        if !save
            .get(partition)
            .and_then(|v| v.get(key))
            .is_some_and(Value::is_object)
        {
            return Err(Invalid("存档必须包含 troop.chars 和 dungeon.stages 对象"));
        }
    }
    if !save.get("inventory").is_some_and(Value::is_object) {
        return Err(Invalid("存档缺少 inventory 对象"));
    }
    let status = save
        .get_mut("status")
        .and_then(Value::as_object_mut)
        .ok_or(Invalid("存档缺少 status 对象"))?;
    let source_uid = status.get("uid").and_then(|value| {
        value
            .as_str()
            .map(str::to_owned)
            .or_else(|| value.as_u64().map(|uid| uid.to_string()))
    });
    if let Some(marker) = &origin {
        if source_uid.as_deref() != Some(marker.uid.as_str()) {
            return Err(Invalid("官服快照 UID 与来源不一致"));
        }
        if !package
            .and_then(|p| p.release.as_ref())
            .is_some_and(|release| {
                release.client_version.as_deref() == Some(marker.client_version.as_str())
                    && release.res_version.as_deref() == Some(marker.res_version.as_str())
            })
        {
            return Err(Invalid("官服快照与本地资源发行版本不一致"));
        }
    }
    let nickname = status
        .get("nickName")
        .or_else(|| status.get("nickname"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let level = status.get("level").and_then(Value::as_i64);
    status.insert("uid".into(), Value::String(uid.to_owned()));
    save.remove(dtnext_state::EXT_PARTITION);
    let prepare = || -> anyhow::Result<PlayerState> {
        let mut state = PlayerState::from_save_shared(serde_json::to_vec(&input)?.into())?;
        let repair = dtnext_rules::save_repair::prepare(&mut state, package, uid)?;
        repair.apply(&mut state)?;
        Ok(state)
    };
    let mut state = prepare().map_err(|err| {
        if origin.is_some() {
            Invalid("官服快照无法转换为本地玩家存档")
        } else {
            SaveImportError::from(err)
        }
    })?;
    if let Some(source) = &origin {
        if let Some(package) = package {
            dtnext_rules::open_server::v3::reconcile_imported_progress(
                &mut state,
                package,
                source.captured_at,
            )
            .map_err(|_| Invalid("官服见习进度无法安全迁移"))?;
        }
        state.set_value(
            &["dnExt", "officialImport"],
            serde_json::to_value(source).map_err(anyhow::Error::from)?,
        )?;
    }
    if let Some(archive) = supplied_mail_archive.as_ref() {
        dtnext_rules::mail::merge_archive_snapshot(&mut state, archive)
            .map_err(|_| Invalid("官服邮件夹快照无法安全导入"))?;
    }
    state.clear_dirty();
    Ok((
        state,
        SaveImport {
            source_uid,
            nickname,
            level,
            existed: false,
            origin,
            guard: None,
            preview: None,
        },
    ))
}

fn snapshot(state: &mut PlayerState) -> Result<Value, SaveImportError> {
    dtnext_json::from_slice(&state.storage_bytes())
        .map_err(|err| anyhow::anyhow!("read normalized import snapshot: {err}").into())
}

fn source(value: &Value) -> Result<Option<OfficialSource>, SaveImportError> {
    value
        .pointer("/dnExt/officialImport")
        .map(|marker| {
            serde_json::from_value::<OfficialSource>(marker.clone())
                .ok()
                .filter(OfficialSource::valid)
                .ok_or(SaveImportError::Conflict(
                    "本地档的官服来源无效，请新建存档",
                ))
        })
        .transpose()
}

fn verify_origin(result: &SaveImport, previous: Option<&Value>) -> Result<(), SaveImportError> {
    if let Some(origin) = &result.origin {
        if let Some(previous) = previous.map(source).transpose()?.flatten() {
            if previous.uid != origin.uid {
                return Err(SaveImportError::Conflict(
                    "本地档属于另一个官服 UID，请新建存档",
                ));
            }
        }
    }
    Ok(())
}

fn guard(value: &Value) -> Result<[u8; 32], SaveImportError> {
    let bytes = serde_json::to_vec(value).map_err(anyhow::Error::from)?;
    Ok(Sha256::digest(bytes).into())
}

fn stats(value: &Value) -> SaveImportStats {
    let status = &value["status"];
    let chars = value["troop"]["chars"].as_object();
    let stages = value["dungeon"]["stages"].as_object();
    let counts = value["inventory"].as_object();
    SaveImportStats {
        nickname: status["nickName"]
            .as_str()
            .or_else(|| status["nickname"].as_str())
            .map(str::to_owned),
        level: status["level"].as_i64(),
        operators: chars.map_or(0, |rows| rows.len()),
        elite2: chars.map_or(0, |rows| {
            rows.values()
                .filter(|row| row["evolvePhase"].as_i64().unwrap_or_default() >= 2)
                .count()
        }),
        cleared_stages: stages.map_or(0, |rows| {
            rows.values()
                .filter(|row| row["completeTimes"].as_i64().unwrap_or_default() > 0)
                .count()
        }),
        item_types: counts.map_or(0, |rows| {
            rows.values()
                .filter(|row| row.as_i64().unwrap_or_default() > 0)
                .count()
        }),
        mail_collections: value
            .pointer("/dnExt/mailCollection/collections")
            .and_then(Value::as_array)
            .map_or(0, Vec::len),
        gold: status["gold"].as_i64(),
        orundum: status["diamondShard"].as_i64(),
        android_diamond: status["androidDiamond"].as_i64(),
        ios_diamond: status["iosDiamond"].as_i64(),
    }
}

fn preview(
    state: &mut PlayerState,
    mut result: SaveImport,
    previous: Option<Value>,
) -> Result<SaveImport, SaveImportError> {
    let after = snapshot(state)?;
    let keys = |value: &Value| {
        value
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, _)| name.as_str() != dtnext_state::EXT_PARTITION)
            .map(|(name, _)| name.clone())
            .collect::<BTreeSet<_>>()
    };
    let before_keys = previous.as_ref().map(keys).unwrap_or_default();
    let after_keys = keys(&after);
    let changed_partitions = before_keys
        .intersection(&after_keys)
        .filter(|name| {
            previous
                .as_ref()
                .is_some_and(|v| v.get(*name) != after.get(*name))
        })
        .cloned()
        .collect();
    let previous_source = previous.as_ref().map(source).transpose()?.flatten();
    result.guard = previous.as_ref().map(guard).transpose()?.map(|digest| {
        digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    });
    result.preview = Some(SaveImportPreview {
        before: previous.as_ref().map(stats),
        after: stats(&after),
        added_partitions: after_keys.difference(&before_keys).cloned().collect(),
        removed_partitions: before_keys.difference(&after_keys).cloned().collect(),
        changed_partitions,
        previous_source,
    });
    Ok(result)
}

/// A fresh desktop-slot preview uses the very same normalized candidate as
/// the real import, but has no player store or existing player's state.
pub fn preview_new_import(package: &Package, bytes: &[u8]) -> Result<SaveImport, SaveImportError> {
    let (mut state, result) = prepare_candidate("1", bytes, Some(package))?;
    preview(&mut state, result, None)
}
