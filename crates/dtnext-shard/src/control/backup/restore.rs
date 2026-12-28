use super::*;

fn digest(value: &Value) -> Result<String, BackupError> {
    Ok(format!("{:x}", Sha256::digest(encode(value)?)))
}

struct PartitionDiff<'a> {
    added: Vec<&'a String>,
    removed: Vec<&'a String>,
    changed: Vec<&'a String>,
}

impl<'a> PartitionDiff<'a> {
    fn between(before: &'a Value, after: &'a Value) -> Result<Self, BackupError> {
        let old = before.as_object().ok_or(BackupError::Storage)?;
        let new = after.as_object().ok_or(BackupError::Storage)?;
        let added: Vec<_> = new.keys().filter(|key| !old.contains_key(*key)).collect();
        let removed: Vec<_> = old.keys().filter(|key| !new.contains_key(*key)).collect();
        let changed: Vec<_> = old
            .iter()
            .filter_map(|(key, value)| {
                new.get(key)
                    .filter(|incoming| *incoming != value)
                    .map(|_| key)
            })
            .collect();
        Ok(Self {
            added,
            removed,
            changed,
        })
    }

    fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

impl PlayerBackups<'_> {
    fn read_snapshot(
        &self,
        worker: &ShardWorker,
        id: &str,
    ) -> Result<(&Backup, Vec<u8>), BackupError> {
        validate_id(id)?;
        let backup = self
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or(Missing("备份不存在"))?;
        if backup.package_hash != self.package_hash {
            return Err(Conflict("备份与当前内容包不同，不能跨包恢复"));
        }
        let raw = worker
            .store
            .as_ref()
            .ok_or(BackupError::Storage)?
            .aux_get(&self.snapshot_key(id))
            .map_err(storage)?
            .ok_or(BackupError::Storage)?;
        if raw.len() != backup.size
            || raw.len() > MAX_SAVE_BYTES
            || format!("{:x}", Sha256::digest(&raw)) != backup.checksum
        {
            return Err(BackupError::Storage);
        }
        Ok((backup, raw))
    }

    pub(super) fn restore(
        self,
        worker: &mut ShardWorker,
        id: &str,
        guard: Option<&str>,
    ) -> BackupResult {
        let uid = self.uid;
        let (backup, raw) = self.read_snapshot(worker, id)?;
        let live = worker.live_snapshot(uid)?;
        let mut before: Value = dtnext_json::from_slice(&live).map_err(storage)?;
        let mut after: Value = dtnext_json::from_slice(&raw).map_err(storage)?;
        // 逐出再读会重排分区和钱包字段，预览凭据应与差异比较一样忽略对象键序。
        before.sort_all_objects();
        after.sort_all_objects();
        let changes = PartitionDiff::between(&before, &after)?;
        let equal = changes.is_empty();
        let expected = digest(
            &json!({"uid":uid,"id":id,"current":digest(&before)?,"backup":digest(&after)?}),
        )?;
        let Some(guard) = guard else {
            return Ok(json!({
                "uid":uid, "backup":backup, "guard":expected, "equal":equal,
                "canRestore":!equal && self.entries.len() < MAX_BACKUPS,
                "added":changes.added,"removed":changes.removed,"changed":changes.changed
            }));
        };
        if guard != expected {
            return Err(Conflict("当前存档或备份已变化，请重新预览"));
        }
        if equal {
            return Ok(json!({"id":id,"applied":false}));
        }
        self.apply_restore(worker, id, raw, live)
    }

    fn apply_restore(
        mut self,
        worker: &mut ShardWorker,
        id: &str,
        raw: Vec<u8>,
        live: Vec<u8>,
    ) -> BackupResult {
        let uid = self.uid;
        let request_id = self.request_id;
        let _replacement = worker.resources.begin_save_replace(uid).map_err(Conflict)?;
        if self.entries.len() >= MAX_BACKUPS {
            return Err(Conflict("需要一个空备份位来保留恢复前的存档"));
        }
        let mut candidate = PlayerState::from_save_shared(raw.into()).map_err(storage)?;
        let player = worker
            .players
            .get_mut(uid)
            .expect("restore source is resident");
        candidate
            .prepare_replacement_delta(&player.player)
            .map_err(storage)?;
        let rescue_id: String = {
            let bytes = rand::random::<[u8; 16]>();
            bytes
                .into_iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        };
        if self.entries.iter().any(|entry| entry.id == rescue_id) {
            return Err(BackupError::Storage);
        }
        self.prepend(&rescue_id, "恢复前自动备份", &live, true);
        let snapshot_key = self.snapshot_key(&rescue_id);
        let name = dtnext_rules::social_profile::nickname(&mut candidate);
        let candidate = crate::commit::Committed::replace(
            worker.store.as_mut().ok_or(BackupError::Storage)?,
            uid,
            crate::commit::PlayerWrite::joint(self.now, crate::persist::OP_RESTORE_BACKUP)
                .with_rows([
                    (self.index_key, encode(&self.entries)?),
                    (snapshot_key, live),
                ], "恢复备份需要分片持久化"),
            candidate,
            true,
        ).map_err(storage)?;
        worker.social_directory.observe_name(worker.shard_id, uid, name);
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
