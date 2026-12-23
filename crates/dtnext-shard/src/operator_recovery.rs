mod operator_backup {
    //! 玩家备份保存在所属分片的 aux 中，不暴露内部存档或使用路径作为备份 ID。

    use crate::{PlayerState, ShardWorker};
    use dtnext_ops::backup::{BackupAction, BackupError, BackupOperation, BackupResult};
    use serde::{Deserialize, Serialize};
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};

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

    fn digest(value: &Value) -> Result<String, BackupError> {
        Ok(format!("{:x}", Sha256::digest(encode(value)?)))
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
            use BackupError::{Conflict, Invalid, Missing};
            if uid.trim().is_empty()
                || uid.chars().count() > 64
                || uid.chars().any(char::is_control)
            {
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
            let snapshot_key = |id: &str| format!("ops-backup:{id}:{uid}");
            let store = self.store.as_ref().ok_or(BackupError::Storage)?;
            let mut index: Vec<Backup> = match store.aux_get(&index_key).map_err(storage)? {
                Some(raw) => dtnext_json::from_slice(&raw).map_err(storage)?,
                None => Vec::new(),
            };
            let action = match op {
                BackupOperation::List => {
                    return Ok(json!({
                        "entries": index, "limit": MAX_BACKUPS, "currentPackageHash": package_hash
                    }))
                }
                BackupOperation::Write(action) => action,
            };
            let make_live = |worker: &mut ShardWorker| -> Result<Vec<u8>, BackupError> {
                let mut state = worker.player_mut(uid).map_err(storage)?.player.fork();
                let raw = state.storage_bytes();
                if raw.len() > MAX_SAVE_BYTES {
                    return Err(Conflict("玩家存档超过 8 MiB 备份上限"));
                }
                Ok(raw)
            };
            match action {
                BackupAction::Create { id, label } => {
                    validate_id(&id)?;
                    let label = label.trim();
                    if label.chars().count() > 60 || label.chars().any(char::is_control) {
                        return Err(Invalid("备注最多 60 个字符且不能有控制字符"));
                    }
                    if let Some(existing) = index.iter().find(|entry| entry.id == id) {
                        if existing.rescue || existing.label != label {
                            return Err(Conflict("该备份 ID 已被使用"));
                        }
                        return Ok(json!({"backup":existing,"alreadyCreated":true}));
                    }
                    if index.len() >= MAX_BACKUPS {
                        return Err(Conflict("备份位已满，请先删除不再需要的备份"));
                    }
                    let raw = make_live(self)?;
                    index.insert(
                        0,
                        Backup {
                            id: id.clone(),
                            label: label.to_owned(),
                            created_at: now,
                            size: raw.len(),
                            rescue: false,
                            package_hash,
                            checksum: format!("{:x}", Sha256::digest(&raw)),
                        },
                    );
                    self.store
                        .as_mut()
                        .ok_or(BackupError::Storage)?
                        .commit_aux_only(
                            uid,
                            &[(index_key, encode(&index)?), (snapshot_key(&id), raw)],
                            &[],
                        )
                        .map_err(storage)?;
                    tracing::info!(uid, backup_id = id, request_id, "operator backup created");
                    Ok(json!({"backup":index[0],"alreadyCreated":false}))
                }
                BackupAction::Delete { id } => {
                    validate_id(&id)?;
                    let Some(pos) = index.iter().position(|entry| entry.id == id) else {
                        return Err(Missing("备份不存在"));
                    };
                    index.remove(pos);
                    self.store.as_mut().ok_or(BackupError::Storage)?
                        .commit_aux_only(uid, &[(index_key, encode(&index)?)], &[snapshot_key(&id)])
                        .map_err(storage)?;
                    tracing::info!(uid, backup_id = id, request_id, "operator backup deleted");
                    Ok(json!({"id":id}))
                }
                BackupAction::Preview { ref id } | BackupAction::Restore { ref id, .. } => {
                    validate_id(id)?;
                    let backup = index
                        .iter()
                        .find(|entry| entry.id == *id)
                        .ok_or(Missing("备份不存在"))?;
                    if backup.package_hash != package_hash {
                        return Err(Conflict("备份与当前内容包不同，不能跨包恢复"));
                    }
                    let raw = store
                        .aux_get(&snapshot_key(id))
                        .map_err(storage)?
                        .ok_or(BackupError::Storage)?;
                    if raw.len() != backup.size
                        || raw.len() > MAX_SAVE_BYTES
                        || format!("{:x}", Sha256::digest(&raw)) != backup.checksum
                    {
                        return Err(BackupError::Storage);
                    }
                    let live = make_live(self)?;
                    let mut before: Value = dtnext_json::from_slice(&live).map_err(storage)?;
                    let mut after: Value = dtnext_json::from_slice(&raw).map_err(storage)?;
                    // 逐出再读会重排分区和钱包字段，预览凭据应与差异比较一样忽略对象键序。
                    before.sort_all_objects();
                    after.sort_all_objects();
                    let old = before.as_object().ok_or(BackupError::Storage)?;
                    let new = after.as_object().ok_or(BackupError::Storage)?;
                    let added: Vec<_> = new.keys().filter(|key| !old.contains_key(*key)).collect();
                    let removed: Vec<_> =
                        old.keys().filter(|key| !new.contains_key(*key)).collect();
                    let changed: Vec<_> = old
                        .iter()
                        .filter_map(|(key, value)| {
                            new.get(key)
                                .filter(|incoming| *incoming != value)
                                .map(|_| key)
                        })
                        .collect();
                    let equal = added.is_empty() && removed.is_empty() && changed.is_empty();
                    let expected = digest(
                        &json!({"uid":uid,"id":id,"current":digest(&before)?,"backup":digest(&after)?}),
                    )?;
                    let BackupAction::Restore { guard, .. } = &action else {
                        return Ok(
                            json!({"uid":uid,"backup":backup,"guard":expected,"equal":equal,
                        "canRestore":!equal && index.len() < MAX_BACKUPS,
                        "added":added,"removed":removed,"changed":changed}),
                        );
                    };
                    if *guard != expected {
                        return Err(Conflict("当前存档或备份已变化，请重新预览"));
                    }
                    if equal {
                        return Ok(json!({"id":id,"applied":false}));
                    }
                    let _replacement = self.resources.begin_save_replace(uid).map_err(Conflict)?;
                    if index.len() >= MAX_BACKUPS {
                        return Err(Conflict("需要一个空备份位来保留恢复前的存档"));
                    }
                    let mut candidate =
                        PlayerState::from_save_shared(raw.into()).map_err(storage)?;
                    let player = self.players.get_mut(uid).expect("restore source is resident");
                    candidate.prepare_replacement_delta(&player.player).map_err(storage)?;
                    let rescue_id: String = {
                        let bytes = rand::random::<[u8; 16]>();
                        bytes
                            .into_iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect()
                    };
                    if index.iter().any(|entry| entry.id == rescue_id) {
                        return Err(BackupError::Storage);
                    }
                    index.insert(
                        0,
                        Backup {
                            id: rescue_id.clone(),
                            label: "恢复前自动备份".to_owned(),
                            created_at: now,
                            size: live.len(),
                            rescue: true,
                            package_hash,
                            checksum: format!("{:x}", Sha256::digest(&live)),
                        },
                    );
                    self.store
                        .as_mut()
                        .ok_or(BackupError::Storage)?
                        .restore_operator_backup(
                            uid,
                            &mut candidate,
                            &[
                                (index_key, encode(&index)?),
                                (snapshot_key(&rescue_id), live),
                            ],
                        )
                        .map_err(storage)?;
                    self.social_directory.observe_name(
                        self.shard_id,
                        uid,
                        dtnext_rules::social_profile::nickname(&mut candidate),
                    );
                    player.publish_state(candidate);
                    player.clear_derived_caches();
                    tracing::info!(
                        uid,
                        backup_id = id,
                        rescue_id,
                        request_id,
                        "operator backup restored"
                    );
                    Ok(json!({"id":id,"applied":true,"rescueId":rescue_id}))
                }
            }
        }
    }
}

mod operator_replay {
    use crate::{ControlError, ControlResult, PlayerState, ShardWorker};
    use dtnext_ops::read_timing::Phase;
    use dtnext_rules::battle::archive;

    pub(super) fn replay_index(
        player: &mut PlayerState,
        uid: &str,
        rules: Option<&mut Phase>,
    ) -> ControlResult<Vec<u8>> {
        let dungeon = player.get(&["dungeon"]).unwrap_or_default();
        let battle = player
            .get(&[dtnext_state::EXT_PARTITION, "battle"])
            .unwrap_or_default();
        let rows = Phase::observe(rules, || {
            archive::recordings(&dungeon, &battle, "live", uid, None)
                .into_iter()
                .map(|item| item.row)
                .collect::<Vec<_>>()
        });
        let data = serde_json::to_vec(&rows)
            .map_err(|_| ControlError::new("cannot encode replay index"))?;
        if data.len() > 1024 * 1024 {
            return Err(ControlError::new(
                "replay index too large; inspect a stopped snapshot",
            ));
        }
        Ok(data)
    }

    impl ShardWorker {
        pub(super) fn control_read_replay(
            &mut self,
            uid: &str,
            selector: &str,
        ) -> ControlResult<Option<String>> {
            crate::validate_control_token(uid, "uid")?;
            let (stage, record) = selector
                .split_once('~')
                .map_or((selector, None), |(s, id)| (s, Some(id)));
            if !archive::valid_stage(stage) || record.is_some_and(|id| !archive::valid_hash(id)) {
                return Err(ControlError::new("invalid replay selector"));
            }
            if !self
                .known_player(uid)
                .map_err(|_| ControlError::new("could not load replay player"))?
            {
                return Ok(None);
            }
            let player = &mut self
                .player_mut(uid)
                .map_err(|_| ControlError::new("could not load replay player"))?
                .player;
            let dungeon = player.get(&["dungeon"]).unwrap_or_default();
            let battle = player
                .get(&[dtnext_state::EXT_PARTITION, "battle"])
                .unwrap_or_default();
            let records = archive::recordings(&dungeon, &battle, "live", uid, Some(stage));
            if records.is_empty() {
                return Ok(None);
            }
            let selected =
                archive::select(records, record).map_err(|e| ControlError::new(e.to_string()))?;
            archive::decode(selected.encoded, Some(stage))
                .map_err(|e| ControlError::new(e.to_string()))?;
            Ok(Some(selected.encoded.to_owned()))
        }
    }
}
