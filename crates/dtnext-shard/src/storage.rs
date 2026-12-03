//! 分片存储：WAL、玩家分区、惰性恢复与快照的生命周期。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use dtnext_state::PlayerState;
use dtnext_store::Store as PlayerDb;

use crate::persist::{self, PendingRecord, WalWriter};
use crate::{replay, PlayerSeed, PlayerWorker, ShardWorker};

/// 分片持久化状态：状态库（redb）+ WAL 尾部 + WAL 写入器。
pub(super) struct ShardStore {
    dir: PathBuf,
    shard_id: u32,
    /// 玩家状态库（按分区分行；只写被改过的分区）。
    db: PlayerDb,
    /// 快照之后、尚未物化进 players 的 WAL 记录位置（按 uid 分组）。
    pending: HashMap<String, Vec<PendingRecord>>,
    wal: WalWriter,
    /// 追加失败后可能存在半条记录；在恢复扫描前禁止继续向该尾部写入。
    wal_failed: bool,
    /// 下一条 WAL 记录的序号。
    next_seq: u64,
    /// 最近一次快照覆盖到的序号（< seq 的记录都已落库）。
    snapshot_seq: u64,
    last_snapshot_at: Instant,
    /// 自上次快照以来写过 WAL 的玩家（快照只落这些玩家的脏分区）。
    dirty: HashSet<String>,
    /// 需要写入完整基线的玩家，包括新账号和整档导入。
    full_save: HashSet<String>,
}

pub(super) struct StorageStatus {
    pub(super) usable: bool,
    pub(super) wal_bytes: u64,
    pub(super) log_dir: String,
}

impl ShardStore {
    pub(super) fn open(log_dir: &Path, shard_id: usize, cache_bytes: usize) -> Result<Self> {
        let dir = log_dir.join(format!("shard-{shard_id}"));
        let db_path = dir.join(dtnext_store::PLAYER_DB_FILE);
        let db = PlayerDb::open(&db_path, cache_bytes)
            .with_context(|| format!("open state store {}", db_path.display()))?;
        // 常规快照边界来自状态库，先读取它可直接过滤已落库的 WAL 帧。
        let read_checkpoint = || -> Result<u64> {
            Ok(db.meta_get("snapshot_seq")?
                .as_deref()
                .and_then(dtnext_store::decode_seq)
                .unwrap_or(0))
        };
        let mut recovery = persist::recover(&dir, shard_id as u32, read_checkpoint()?)?;
        let imported = import_legacy_state(&db, &dir, &mut recovery)
            .with_context(|| format!("import legacy state in {}", dir.display()))?;
        if imported > 0 {
            recovery.advance_checkpoint(&dir, shard_id as u32, read_checkpoint()?)?;
            tracing::info!(
                shard = shard_id,
                players = imported,
                "imported legacy snapshot/cold into state store"
            );
        }
        Ok(Self {
            dir,
            shard_id: shard_id as u32,
            db,
            pending: recovery.pending,
            wal: recovery.wal,
            wal_failed: false,
            next_seq: recovery.next_seq,
            snapshot_seq: recovery.snapshot_seq,
            last_snapshot_at: Instant::now(),
            dirty: HashSet::new(),
            full_save: HashSet::new(),
        })
    }

    pub(super) fn next_seq(&self) -> u64 {
        self.next_seq
    }

    pub(super) fn status(&self) -> StorageStatus {
        StorageStatus {
            usable: !self.wal_failed,
            wal_bytes: store_log_bytes(&self.dir),
            log_dir: self.dir.to_string_lossy().into_owned(),
        }
    }

    pub(super) fn player_ids(&self) -> Result<Vec<String>> {
        let mut ids = self.db.player_ids()?;
        ids.extend(self.pending.keys().cloned());
        Ok(ids)
    }

    /// 判定是否已有恢复来源，不物化玩家。
    pub(super) fn has_player(&self, uid: &str) -> Result<bool> {
        Ok(self.pending.contains_key(uid) || self.db.load_player(uid)?.is_some())
    }

    /// 非玩家数据读取（邮件行等）。
    pub(super) fn aux_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        self.db.aux_get(key)
    }

    /// 非玩家数据写入（立即 fsync；邮件行没有 WAL 重放兜底）。
    pub(super) fn aux_set(&self, key: &str, value: &[u8]) -> Result<()> {
        self.db.aux_set_durable(key, value)
    }

    pub(super) fn aux_apply_durable(&self, upserts: &[(String, Vec<u8>)]) -> Result<()> {
        self.db.aux_apply_durable(upserts, &[])
    }

    pub(super) fn append(&mut self, ts: i64, uid: &str, op: u16, payload: &[u8]) {
        if let Err(err) = self.append_checked(ts, uid, op, payload) {
            tracing::warn!(
                shard = self.shard_id,
                error = %err,
                "append wal failed"
            );
        }
    }

    /// 候选态提交不能吞掉追加错误：只有写入成功才能发布状态或确认待投递事件。
    pub(super) fn append_checked(
        &mut self,
        ts: i64,
        uid: &str,
        op: u16,
        payload: &[u8],
    ) -> Result<()> {
        if self.wal_failed {
            anyhow::bail!("WAL append disabled after an earlier failure; recovery required");
        }
        if let Err(err) = self.wal.append(ts, uid, op, payload) {
            self.wal_failed = true;
            return Err(err);
        }
        self.next_seq = self.wal.seq();
        self.dirty.insert(uid.to_string());
        Ok(())
    }

    pub(super) fn append_save_import(
        &mut self,
        uid: &str,
        payload: Vec<u8>,
        resident: bool,
    ) -> Result<()> {
        let seq = self.next_seq;
        self.append_checked(0, uid, persist::OP_SAVE_IMPORT, &payload)?;
        if resident {
            self.full_save.insert(uid.to_owned());
        } else {
            self.pending
                .entry(uid.to_owned())
                .or_default()
                .push(PendingRecord::save_import(seq, payload));
        }
        Ok(())
    }

    fn removed_partitions(&self, uid: &str, state: &PlayerState) -> Result<Vec<String>> {
        let Some((_, existing)) = self.db.load_player(uid)? else {
            return Ok(Vec::new());
        };
        let incoming: HashSet<_> = state.partition_keys().collect();
        Ok(existing
            .into_iter()
            .map(|(key, _)| key)
            .filter(|key| !incoming.contains(key.as_str()))
            .collect())
    }

    /// 已物化的候选态包含 seq < next_seq 的操作；基线和辅助行在同一事务提交。
    pub(super) fn save_player_and_aux_durable(
        &mut self,
        uid: &str,
        state: &mut PlayerState,
        row: (String, Vec<u8>),
    ) -> Result<()> {
        let removed = if self.full_save.contains(uid) {
            self.removed_partitions(uid, state)?
        } else {
            Vec::new()
        };
        let parts = state.take_full_partitions();
        self.db
            .save_player_and_aux_durable(uid, self.next_seq, &parts, &removed, &[row])?;
        self.dirty.remove(uid);
        self.full_save.remove(uid);
        Ok(())
    }

    pub(super) fn backup_remove(&self, index: (String, Vec<u8>), snapshot: String) -> Result<()> {
        self.db.aux_apply_durable(&[index], &[snapshot])
    }

    pub(super) fn restore_operator_backup(
        &mut self,
        uid: &str,
        candidate: &mut PlayerState,
        aux: &[(String, Vec<u8>)],
    ) -> Result<()> {
        let removed = self.removed_partitions(uid, candidate)?;
        let parts = candidate.take_full_partitions();
        // 基线、被移除分区和救援快照一起提交。旧 WAL 不再覆盖本次恢复。
        self.db.save_player_and_aux_durable(uid, self.next_seq, &parts, &removed, aux)?;
        self.dirty.remove(uid);
        self.full_save.remove(uid);
        Ok(())
    }

    fn save_evicted(&mut self, uid: &str, state: &PlayerState) -> Result<()> {
        // 提交失败时保留驻留状态以及它的脏位。
        let mut pending = state.fork();
        let (parts, removed) = if self.full_save.contains(uid) {
            (
                pending.take_full_partitions(),
                self.removed_partitions(uid, state)?,
            )
        } else {
            (pending.take_persist_partitions(), Vec::new())
        };
        self.db
            .save_player_durable(uid, self.next_seq, &parts, &removed)?;
        self.full_save.remove(uid);
        Ok(())
    }

    fn snapshot_due(&self, interval: Duration) -> bool {
        self.next_seq != self.snapshot_seq && self.last_snapshot_at.elapsed() >= interval
    }

    /// 先保存驻留玩家与未物化的 WAL 尾部，再推进检查点并轮换 WAL。
    fn snapshot(
        &mut self,
        seed: &PlayerSeed,
        context: &replay::Context<'_>,
        players: &mut HashMap<String, PlayerWorker>,
    ) -> Result<()> {
        let seq = self.next_seq;
        if seq == self.snapshot_seq {
            return Ok(());
        }
        let started = Instant::now();
        let mut written = SnapshotStats::default();
        let dirty: Vec<_> = self.dirty.iter().cloned().collect();
        for uid in dirty {
            if let Some(player) = players.get_mut(&uid) {
                self.write_snapshot_player(&uid, seq, &mut player.player, &mut written)
                    .with_context(|| format!("save player {uid} partitions"))?;
            }
        }
        let pending_uids: Vec<_> = self.pending.keys().cloned().collect();
        for uid in pending_uids {
            if players.contains_key(&uid) {
                continue;
            }
            let mut state = self.materialize(seed, context, &uid)?;
            self.write_snapshot_player(&uid, seq, &mut state, &mut written)
                .with_context(|| format!("save pending player {uid} partitions"))?;
        }
        // 分区行先持久化，之后才可回收它们覆盖的 WAL。
        self.db.flush_durable(seq)?;
        self.pending.clear();
        self.wal.close();
        persist::delete_wal_files_before(&self.dir, seq);
        self.wal = WalWriter::create(&self.dir, self.shard_id, seq)?;
        self.snapshot_seq = seq;
        self.last_snapshot_at = Instant::now();
        self.dirty.clear();
        tracing::info!(
            shard = self.shard_id,
            seq,
            players = written.players,
            partitions = written.partitions,
            bytes = written.bytes,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "shard state store snapshot written"
        );
        Ok(())
    }

    fn write_snapshot_player(
        &mut self,
        uid: &str,
        seq: u64,
        state: &mut PlayerState,
        written: &mut SnapshotStats,
    ) -> Result<()> {
        let (parts, removed) = if self.full_save.contains(uid) {
            let removed = self.removed_partitions(uid, state)?;
            (state.take_full_partitions(), removed)
        } else {
            (state.take_persist_partitions(), Vec::new())
        };
        if parts.is_empty() {
            return Ok(());
        }
        self.db.save_player(uid, seq, &parts, &removed)?;
        self.full_save.remove(uid);
        written.players += 1;
        written.partitions += parts.len();
        written.bytes += parts.iter().map(|(_, bytes)| bytes.len()).sum::<usize>();
        Ok(())
    }

    fn compact(&mut self) {
        match self.db.compact() {
            Ok(compacted) => {
                tracing::info!(shard = self.shard_id, compacted, "state store compacted")
            }
            Err(err) => tracing::warn!(error = %err, "state store compaction failed"),
        }
    }

    fn close(mut self) {
        self.wal.close();
    }

    /// 物化一个玩家：状态库分区行 > 种子，然后按序重放 seq >= base_seq 的尾部记录。
    pub(super) fn materialize(
        &mut self,
        seed: &PlayerSeed,
        context: &replay::Context<'_>,
        uid: &str,
    ) -> Result<PlayerState> {
        let package = context.package;
        let loaded = self
            .db
            .load_player(uid)
            .with_context(|| format!("load state rows for uid {uid}"))?;
        let (base_seq, mut state) = match loaded {
            Some((base_seq, parts)) => (
                base_seq,
                PlayerState::from_parts(parts)
                    .with_context(|| format!("rebuild state for uid {uid}"))?,
            ),
            None => {
                // 种子里没有基线：标记首次落库写全量，否则只写脏分区会丢其余分区。
                self.full_save.insert(uid.to_string());
                let mut state = seed
                    .load()
                    .with_context(|| format!("load seed state for uid {uid}"))?;
                if matches!(seed, PlayerSeed::Minimal)
                    && self
                        .pending
                        .get(uid)
                        .is_none_or(|records| records.is_empty())
                {
                    dtnext_rules::gacha::initialize_fresh_gacha_pity(&mut state)?;
                    // 独立来源日志先于其它玩家操作；即使首次寻访前崩溃，也不会丢失新建证明。
                    self.append_checked(
                        0,
                        uid,
                        persist::OP_GACHA_FRESH_ORIGIN,
                        b"{\"version\":3,\"source\":\"minimal\"}",
                    )?;
                }
                (0u64, state)
            }
        };
        let records = self
            .pending
            .get(uid)
            .map(|records| persist::load_pending(uid, records, base_seq))
            .transpose()?
            .unwrap_or_default();
        for record in &records {
            replay::validate_pending_format(record)?;
        }
        // 旧存档把服务端扩展键（战斗凭证/回放/抽卡保底/每日刷新标记）塞在业务分区里：
        // 物化时一次性搬进服务端专用分区 `dnExt`（幂等），再重放 WAL。
        let migrated = dtnext_rules::migrate_extensions(&mut state);
        if migrated > 0 {
            tracing::info!(
                shard = self.shard_id,
                uid,
                keys = migrated,
                "migrated legacy extension keys into dnExt"
            );
        }
        for record in records {
            if record.op == persist::OP_SAVE_IMPORT {
                let seq = record.seq;
                state = PlayerState::from_save_shared(Arc::new(record.payload))
                    .with_context(|| format!("replay save import seq {seq} for uid {uid}"))?;
                self.full_save.insert(uid.to_owned());
                continue;
            }
            if record.op == persist::OP_SAVE_REPAIR {
                dtnext_rules::save_repair::replay(&mut state, &record.payload)
                    .with_context(|| {
                        format!("replay save repair seq {} for uid {uid}", record.seq)
                    })?;
                continue;
            }
            context.apply(&mut state, &record);
        }
        let repair = dtnext_rules::save_repair::prepare(&mut state, package.map(Arc::as_ref), uid)?;
        if !repair.is_empty() {
            // WAL 必须成功才发布候选态；失败保留 pending，下一次物化仍能完整恢复。
            self.wal
                .append(0, uid, persist::OP_SAVE_REPAIR, &repair.payload()?)?;
            self.next_seq = self.wal.seq();
            self.dirty.insert(uid.to_string());
            repair.apply(&mut state)?;
            tracing::warn!(shard = self.shard_id, uid, paths = ?repair.paths,
                "repaired player save fields; originals retained in dnExt.saveRepair");
        }
        self.pending.remove(uid);
        // 重放/加载产生的 delta 脏位不应跨进程（syncData 总是给全量）；
        // 持久化脏位保留：重放出来的分区仍需要落库。
        state.clear_dirty();
        // 只读请求也可能首次物化并重放日志。快照按分片 dirty 集合枚举玩家，
        // 仅保留分区脏位不足以保存重放结果，随后回收 WAL 会丢失这些修改。
        if self.full_save.contains(uid) || !state.persist_dirty_partitions().is_empty() {
            self.dirty.insert(uid.to_string());
        }
        Ok(state)
    }
}

#[derive(Default)]
struct SnapshotStats {
    players: usize,
    partitions: usize,
    bytes: usize,
}

/// 统计分片目录下日志的字节数；读目录失败时只将这个值记为 0。
fn store_log_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("log") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

/// 把旧版 snapshot.bin / cold.log 一次性导入状态库，然后删除旧文件。
///
/// 旧快照的每个玩家 blob 拆成顶层分区行（base_seq = 快照 seq）；cold 行保留自己的
/// base_seq（= 淘汰时的 WAL 序号）。返回导入的玩家数。
fn import_legacy_state(
    db: &PlayerDb,
    dir: &Path,
    recovery: &mut persist::Recovery,
) -> Result<usize> {
    import_legacy_state_with_flush(db, dir, recovery, PlayerDb::flush_durable)
}

fn import_legacy_state_with_flush(
    db: &PlayerDb,
    dir: &Path,
    recovery: &mut persist::Recovery,
    flush: impl FnOnce(&PlayerDb, u64) -> Result<()>,
) -> Result<usize> {
    let mut imported = 0usize;
    let mut max_seq = 0u64;
    if let Some(mut snapshot) = recovery.snapshot.take() {
        let seq = snapshot.seq;
        max_seq = max_seq.max(seq);
        let uids: Vec<String> = snapshot.players.keys().cloned().collect();
        for uid in uids {
            let Some(blob) = snapshot.read_blob(&uid)? else {
                continue;
            };
            let parts = dtnext_state::split_save_parts(&blob)
                .with_context(|| format!("split legacy snapshot blob for uid {uid}"))?;
            db.save_player(&uid, seq, &parts, &[])?;
            imported += 1;
        }
        drop(snapshot);
    }
    if recovery.cold.len() > 0 {
        let uids: Vec<String> = recovery.cold.uids().cloned().collect();
        for uid in &uids {
            if let Some((base_seq, _)) = recovery.cold.read(uid)? {
                max_seq = max_seq.max(base_seq);
            }
        }
        for uid in uids {
            let Some((base_seq, blob)) = recovery.cold.read(&uid)? else {
                continue;
            };
            let parts = dtnext_state::split_save_parts(&blob)
                .with_context(|| format!("split legacy cold blob for uid {uid}"))?;
            db.save_player(&uid, base_seq, &parts, &[])?;
            imported += 1;
        }
    }
    if imported > 0 {
        // 导入结果必须在删除旧 snapshot/cold 文件之前落盘：否则 kill -9 会同时失去
        // DB 里的未持久化提交和已删除的旧文件。
        flush(db, max_seq)?;
    }
    if recovery.cold.len() > 0 {
        recovery.cold.clear()?;
    }
    // 旧文件即使为空（冷库没内容）也清掉，避免下次启动误判还有待导入数据。
    for name in [persist::SNAPSHOT_FILE, persist::COLD_FILE] {
        let path = dir.join(name);
        if path.exists() {
            std::fs::remove_file(&path)
                .with_context(|| format!("remove imported legacy file {}", path.display()))?;
        }
    }
    Ok(imported)
}

impl ShardWorker {
    /// LRU 淘汰：持久化启用时将离开内存的分区写入状态库。
    pub(super) fn evict_lru(&mut self) -> Result<()> {
        let victim = self
            .players
            .iter()
            .min_by_key(|(_, player)| player.last_used)
            .map(|(uid, _)| uid.clone());
        let Some(uid) = victim else { return Ok(()) };
        if let Some(store) = self.store.as_mut() {
            store
                .save_evicted(&uid, &self.players[&uid].player)
                .with_context(|| format!("save evicted player {uid}"))?;
        }
        self.players.remove(&uid);
        self.hot_players.remove(&uid);
        tracing::warn!(
            uid = %uid,
            players = self.players.len(),
            persisted = self.store.is_some(),
            "evict player state"
        );
        Ok(())
    }

    pub(super) fn maybe_snapshot(&mut self) {
        let (Some(store), Some(interval)) = (self.store.as_ref(), self.snapshot_interval) else {
            return;
        };
        if !store.snapshot_due(interval) {
            return;
        }
        if let Err(err) = self.snapshot() {
            tracing::warn!(error = %err, "shard snapshot failed");
        }
    }

    pub(super) fn snapshot(&mut self) -> Result<()> {
        let Some(store) = self.store.as_mut() else {
            return Ok(());
        };
        let context = replay::Context::from_resources(&self.resources);
        store.snapshot(&self.seed, &context, &mut self.players)
    }

    /// 关停：写最终快照、压缩库文件并关闭 WAL。
    pub(super) fn shutdown(&mut self) {
        if let Err(err) = self.snapshot() {
            tracing::warn!(error = %err, "final shard snapshot failed");
        }
        if let Some(store) = self.store.as_mut() {
            store.compact();
        }
        self.close();
    }

    /// 只关闭 WAL（不写快照，等同崩溃现场）。
    pub(super) fn close(&mut self) {
        if let Some(store) = self.store.take() {
            store.close();
        }
    }
}


#[cfg(test)]
mod legacy_conversion_tests {
    use super::*;
    use rand::RngCore;
    #[test]
    fn preserves_legacy_sources_until_durable_commit() {
        let dir = std::env::temp_dir().join(format!("dtnext-import-{:016x}", rand::rngs::OsRng.next_u64()));
        std::fs::create_dir(&dir).unwrap();
        let snapshot = [
            0x7b, 0x22, 0x73, 0x74, 0x61, 0x74, 0x75, 0x73, 0x22, 0x3a, 0x7b, 0x22, 0x6c, 0x65,
            0x76, 0x65, 0x6c, 0x22, 0x3a, 0x37, 0x7d, 0x7d, 0x07, 0x00, 0x61, 0x72, 0x63, 0x68,
            0x69, 0x76, 0x65, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x16, 0x00, 0x00,
            0x00, 0xce, 0xbb, 0xf4, 0xd6, 0x44, 0x54, 0x53, 0x46, 0x16, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x65, 0x84, 0xe0, 0xdb,
        ];
        let cold = [
            0x44, 0x54, 0x43, 0x31, 0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0b, 0x00,
            0x63, 0x6f, 0x6c, 0x64, 0x2d, 0x70, 0x6c, 0x61, 0x79, 0x65, 0x72, 0x16, 0x00, 0x00,
            0x00, 0xc4, 0x96, 0x6a, 0xdc, 0x7b, 0x22, 0x73, 0x74, 0x61, 0x74, 0x75, 0x73, 0x22,
            0x3a, 0x7b, 0x22, 0x6c, 0x65, 0x76, 0x65, 0x6c, 0x22, 0x3a, 0x39, 0x7d, 0x7d,
        ];
        let snapshot_path = dir.join(persist::SNAPSHOT_FILE);
        let cold_path = dir.join(persist::COLD_FILE);
        std::fs::write(&snapshot_path, snapshot).unwrap();
        std::fs::write(&cold_path, cold).unwrap();
        let db_path = dir.join("test.redb");
        let db = PlayerDb::open(&db_path, 0).unwrap();
        let mut recovered = persist::recover(&dir, 0, 0).unwrap();
        let failed = import_legacy_state_with_flush(&db, &dir, &mut recovered, |_, _| {
            anyhow::bail!("injected pre-commit failure")
        });
        assert!(failed.is_err());
        assert_eq!(std::fs::read(&snapshot_path).unwrap(), snapshot);
        assert_eq!(std::fs::read(&cold_path).unwrap(), cold);
        drop(recovered);
        let mut recovered = persist::recover(&dir, 0, 0).unwrap();
        assert_eq!(import_legacy_state(&db, &dir, &mut recovered).unwrap(), 2);
        drop(recovered);
        drop(db);
        assert!(!snapshot_path.exists() && !cold_path.exists());
        let db = PlayerDb::open(&db_path, 0).unwrap();
        assert_eq!(db.load_player("archive").unwrap().unwrap().0, 7);
        assert_eq!(db.load_player("cold-player").unwrap().unwrap().0, 9);
        drop(db);
    }
}
