//! 分片存储：WAL、玩家分区、惰性恢复与快照的生命周期。

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use dtnext_state::PlayerState;
use dtnext_core::config::ShardDatabase;
use dtnext_store::PlayerStore as PlayerDb;

use dtnext_store::wal::{self, AppendDurability, PendingRecord, WalWriter};

use crate::persist;
use crate::{replay, PlayerSeed, PlayerWorker, ShardWorker};

/// 分片持久化状态：状态库 + WAL 尾部 + WAL 写入器。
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
    snapshot_cycle: Option<SnapshotCycle>,
    /// 自上次快照以来写过 WAL 的玩家（快照只落这些玩家的脏分区）。
    dirty: HashSet<String>,
    /// 需要写入完整基线的玩家，包括新账号和整档导入。
    full_save: HashSet<String>,
    delete_epoch: [u8; 16],
}

pub(super) struct StorageStatus {
    pub(super) usable: bool,
    pub(super) wal_bytes: u64,
    pub(super) log_dir: String,
}

impl ShardStore {
    pub(super) fn validate_database(dir: &Path, backend: ShardDatabase) -> Result<()> {
        fn present(path: &Path) -> Result<bool> {
            match std::fs::symlink_metadata(path) {
                Ok(_) => Ok(true),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(err) => Err(err).with_context(|| format!("inspect {}", path.display())),
            }
        }

        let redb = present(&dir.join(dtnext_store::PLAYER_DB_FILE))?;
        let sqlite = present(&dir.join(dtnext_store::SQLITE_SHARD_FILE))?;
        let sidecar = present(&dir.join("state.sqlite3-wal"))? || present(&dir.join("state.sqlite3-shm"))?;
        match backend {
            ShardDatabase::Redb => anyhow::ensure!(!sqlite && !sidecar,
                "SQLite shard exists at {}; refusing to open it as redb", dir.display()),
            ShardDatabase::Sqlite => {
                anyhow::ensure!(!redb,
                    "redb shard exists at {}; SQLite requires a new or explicitly migrated log_dir", dir.display());
                anyhow::ensure!(sqlite || !sidecar, "SQLite baseline missing at {}", dir.display());
            }
        }
        if !redb && !sqlite {
            match std::fs::read_dir(dir) {
                Ok(entries) => {
                    for row in entries {
                        let name = row?.file_name();
                        let name = name.to_string_lossy();
                        anyhow::ensure!(!(name.starts_with("wal-") && name.ends_with(".log")),
                            "existing application WAL without {backend:?} baseline: {}", dir.display());
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err).with_context(|| format!("inspect {}", dir.display())),
            }
        }
        Ok(())
    }

    pub(super) fn open(
        log_dir: &Path,
        shard_id: usize,
        cache_bytes: usize,
        backend: ShardDatabase,
        required: bool,
    ) -> Result<Option<Self>> {
        let dir = log_dir.join(format!("shard-{shard_id}"));
        let fresh = !required
            && (!dir.try_exists()? || dir.read_dir()?.next().transpose()?.is_none());
        let opened = match backend {
            ShardDatabase::Redb => PlayerDb::redb(&dir.join(dtnext_store::PLAYER_DB_FILE), cache_bytes),
            ShardDatabase::Sqlite => PlayerDb::sqlite(&dir.join(dtnext_store::SQLITE_SHARD_FILE), cache_bytes),
        };
        let db = match opened {
            Err(err) if fresh => {
                tracing::warn!(shard = shard_id, error = %err, "new shard database unavailable; running without durability");
                return Ok(None);
            }
            result => result.with_context(|| format!("open {backend:?} shard database {}", dir.display()))?,
        };
        let snapshot_seq = dtnext_store::decode_seq(db.meta_get("snapshot_seq")?.as_deref())
            .context("read shard snapshot sequence")?
            .unwrap_or(0);
        let recovery = wal::recover(&dir, shard_id as u32, snapshot_seq)?;
        Ok(Some(Self {
            dir,
            shard_id: shard_id as u32,
            db,
            pending: recovery.pending,
            wal: recovery.wal,
            wal_failed: false,
            next_seq: recovery.next_seq,
            snapshot_seq,
            last_snapshot_at: Instant::now(),
            snapshot_cycle: None,
            dirty: HashSet::new(),
            full_save: HashSet::new(),
            delete_epoch: rand::random(),
        }))
    }

    pub(super) fn next_seq(&self) -> u64 {
        self.next_seq
    }

    pub(super) fn wal_usable(&self) -> bool {
        !self.wal_failed
    }

    pub(super) fn status(&self) -> StorageStatus {
        StorageStatus {
            usable: self.wal_usable(),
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
        Ok(self.pending.contains_key(uid) || self.db.has_player(uid)?)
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

    /// 候选态提交不能吞掉追加错误：只有写入成功才能发布状态或确认待投递事件。
    pub(super) fn append_checked(
        &mut self,
        ts: i64,
        uid: &str,
        op: u16,
        payload: &[u8],
    ) -> Result<()> {
        let durability = if op == persist::OP_SAVE_IMPORT {
            AppendDurability::Sync
        } else {
            AppendDurability::Flush
        };
        self.append_with_durability(ts, uid, op, payload, durability)
    }

    pub(super) fn append_with_durability(
        &mut self,
        ts: i64,
        uid: &str,
        op: u16,
        payload: &[u8],
        durability: AppendDurability,
    ) -> Result<()> {
        if self.wal_failed {
            anyhow::bail!("WAL append disabled after an earlier failure; recovery required");
        }
        if let Err(err) = self.wal.append(ts, uid, op, payload, durability) {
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
                .push(PendingRecord::owned(seq, 0, persist::OP_SAVE_IMPORT, payload));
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
        self.save_player_and_aux_rows(uid, state, &[row])
    }

    pub(super) fn save_player_and_aux_rows(
        &mut self,
        uid: &str,
        state: &mut PlayerState,
        rows: &[(String, Vec<u8>)],
    ) -> Result<()> {
        let full = self.full_save.contains(uid);
        let removed = if full { self.removed_partitions(uid, state)? } else { Vec::new() };
        let parts = state.snapshot_partitions(full);
        self.db.save_player_and_aux_durable(uid, self.next_seq, &parts, &removed, rows)?;
        state.acknowledge_snapshot();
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
        let parts = candidate.snapshot_partitions(true);
        // 基线、被移除分区和救援快照一起提交。旧 WAL 不再覆盖本次恢复。
        self.db.save_player_and_aux_durable(uid, self.next_seq, &parts, &removed, aux)?;
        candidate.acknowledge_snapshot();
        self.dirty.remove(uid);
        self.full_save.remove(uid);
        Ok(())
    }

    fn save_evicted(&mut self, uid: &str, state: &PlayerState) -> Result<()> {
        let pending = state.encode_pending_deletes()?;
        if pending.is_none() && !self.dirty.contains(uid) && !self.full_save.contains(uid)
            && state.persist_dirty_partitions().is_empty()
        {
            return Ok(());
        }
        let snapshot = self.prepare_snapshot(uid, state)?;
        if let Some(body) = pending {
            let mut row = self.delete_epoch.to_vec();
            row.extend(body);
            let rows = [(format!("pending-delta:{uid}"), row)];
            self.db.save_player_and_aux_durable(uid, self.next_seq, &snapshot.parts, &snapshot.removed, &rows)?;
        } else {
            self.db.save_player_durable(uid, self.next_seq, &snapshot.parts, &snapshot.removed)?;
        }
        self.full_save.remove(uid);
        self.dirty.remove(uid);
        Ok(())
    }

    // The row is a handoff for this service run, not a delta for a later login.
    pub(super) fn take_evicted_deletes(&self, uid: &str) -> Result<Option<dtnext_state::PendingDeletes>> {
        let key = format!("pending-delta:{uid}");
        let Some(row) = self.db.aux_get(&key)? else { return Ok(None) };
        let deletes = row.strip_prefix(self.delete_epoch.as_slice())
            .map(dtnext_state::PendingDeletes::decode).transpose()?;
        self.db.aux_apply_durable(&[], &[key])?;
        Ok(deletes)
    }

    fn prepare_snapshot(&self, uid: &str, state: &PlayerState) -> Result<PlayerSnapshot> {
        let full = self.full_save.contains(uid);
        let removed = if full { self.removed_partitions(uid, state)? } else { Vec::new() };
        Ok(PlayerSnapshot { parts: state.snapshot_partitions(full), removed })
    }

    fn has_snapshot_work(&self) -> bool {
        self.snapshot_cycle.is_some() || self.next_seq != self.snapshot_seq
            || !self.dirty.is_empty() || !self.pending.is_empty()
    }

    fn snapshot_due(&self, interval: Duration) -> bool {
        self.snapshot_cycle.is_some()
            || (self.has_snapshot_work() && self.last_snapshot_at.elapsed() >= interval)
    }

    /// 固定本轮检查点和成员，避免持续写入的玩家让检查点永远追不上。
    /// 周期轮次最多写四个玩家或工作两毫秒；单玩家事务和最终刷盘仍不可拆分。
    fn snapshot_some(
        &mut self,
        seed: &PlayerSeed,
        context: &replay::Context<'_>,
        players: &mut HashMap<String, PlayerWorker>,
        incremental: bool,
    ) -> Result<bool> {
        if !self.has_snapshot_work() {
            return Ok(true);
        }
        anyhow::ensure!(!self.wal_failed, "snapshot disabled after WAL failure; recovery required");
        if self.snapshot_cycle.is_none() {
            let todo = self.dirty.iter().chain(self.pending.keys()).cloned()
                .collect::<BTreeSet<_>>().into_iter().collect();
            self.snapshot_cycle = Some(SnapshotCycle {
                cutoff: self.next_seq,
                todo,
                started: Instant::now(),
                written: SnapshotStats::default(),
            });
        }
        let turn = Instant::now();
        let mut processed = 0usize;
        loop {
            let uid = self.snapshot_cycle.as_mut().expect("snapshot cycle").todo.pop_front();
            let Some(uid) = uid else { break };
            let mut written = SnapshotStats::default();
            let saved = (|| -> Result<()> {
                if let Some(player) = players.get(&uid) {
                    self.write_snapshot_player(&uid, &player.player, &mut written)
                        .with_context(|| format!("save player {uid} partitions"))?;
                } else if self.dirty.contains(&uid) || self.pending.contains_key(&uid) {
                    // 期间已被逐出并 durable 保存的玩家不必重新物化。
                    let state = self.rebuild_player(seed, context, &uid)?;
                    self.write_snapshot_player(&uid, &state, &mut written)
                        .with_context(|| format!("save pending player {uid} partitions"))?;
                }
                Ok(())
            })();
            if let Err(error) = saved {
                self.snapshot_cycle.as_mut().expect("snapshot cycle").todo.push_front(uid);
                return Err(error);
            }
            // 基线事务包含本 UID 当前全部操作（可能新于 cutoff）。随后再发生的
            // 写入会重新标脏，留给下一轮；本轮回收仅覆盖固定 cutoff。
            if let Some(player) = players.get_mut(&uid) {
                player.player.acknowledge_snapshot();
            }
            self.dirty.remove(&uid);
            self.full_save.remove(&uid);
            self.pending.remove(&uid);
            let cycle = self.snapshot_cycle.as_mut().expect("snapshot cycle");
            cycle.written.players += written.players;
            cycle.written.partitions += written.partitions;
            cycle.written.bytes += written.bytes;
            processed += 1;
            if incremental && (processed >= 4 || turn.elapsed() >= Duration::from_millis(2)) {
                break;
            }
        }
        let cycle = self.snapshot_cycle.as_ref().expect("snapshot cycle");
        if !cycle.todo.is_empty() {
            return Ok(false);
        }

        // 所有初始成员都已保存；新玩家/新写入仍保留 dirty/pending。先强制落盘
        // cutoff，再回收仅被该检查点覆盖的日志段，绝不按当前 writer.seq 回收。
        let seq = cycle.cutoff;
        self.db.flush_durable(seq)?;
        self.wal.checkpoint(seq)?;
        self.snapshot_seq = seq;
        self.last_snapshot_at = Instant::now();
        let cycle = self.snapshot_cycle.take().expect("snapshot cycle");
        tracing::info!(
            shard = self.shard_id,
            seq,
            players = cycle.written.players,
            partitions = cycle.written.partitions,
            bytes = cycle.written.bytes,
            elapsed_ms = cycle.started.elapsed().as_millis() as u64,
            "shard state store snapshot written"
        );
        Ok(true)
    }

    fn snapshot(
        &mut self,
        seed: &PlayerSeed,
        context: &replay::Context<'_>,
        players: &mut HashMap<String, PlayerWorker>,
    ) -> Result<()> {
        // 显式/关停快照必须追平期间产生的修复 WAL，而不是只完成旧的周期。
        while self.has_snapshot_work() {
            self.snapshot_some(seed, context, players, false)?;
        }
        Ok(())
    }
    fn write_snapshot_player(
        &self,
        uid: &str,
        state: &PlayerState,
        written: &mut SnapshotStats,
    ) -> Result<()> {
        let snapshot = self.prepare_snapshot(uid, state)?;
        if snapshot.parts.is_empty() && snapshot.removed.is_empty() {
            return Ok(());
        }
        self.db.save_player(uid, self.next_seq, &snapshot.parts, &snapshot.removed)?;
        written.players += 1;
        written.partitions += snapshot.parts.len();
        written.bytes += snapshot.parts.iter().map(|(_, bytes)| bytes.len()).sum::<usize>();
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
        let mut state = self.rebuild_player(seed, context, uid)?;
        if let Some(deletes) = self.take_evicted_deletes(uid)? {
            state.restore_pending_deletes(deletes);
        }
        self.pending.remove(uid);
        Ok(state)
    }

    fn rebuild_player(
        &mut self,
        seed: &PlayerSeed,
        context: &replay::Context<'_>,
        uid: &str,
    ) -> Result<PlayerState> {
        let package = context.package();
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
                    dtnext_rules::onboarding::mark_new(&mut state)?;
                    let payload = br#"{"version":3,"source":"minimal","onboarding":true}"#;
                    let seq = self.next_seq;
                    self.append_checked(0, uid, persist::OP_GACHA_FRESH_ORIGIN, payload)?;
                    self.pending.entry(uid.to_owned()).or_default().push(
                        PendingRecord::owned(seq, 0, persist::OP_GACHA_FRESH_ORIGIN, payload.to_vec()),
                    );
                }
                (0u64, state)
            }
        };
        let records = self.pending.get(uid).map(Vec::as_slice).unwrap_or_default();
        // 第一遍先验证全部正文和相邻格式，再以同一只读游标逐条重放。
        replay::validate_pending_formats(wal::pending_records(uid, records, base_seq))?;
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
        for record in wal::pending_records(uid, records, base_seq) {
            let record = record?;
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
            context.apply(&mut state, &record).with_context(|| {
                format!("replay WAL op {} at seq {} for uid {uid}", record.op, record.seq)
            })?;
        }
        let repair = dtnext_rules::save_repair::prepare(&mut state, package.map(Arc::as_ref), uid)?;
        if !repair.is_empty() {
            // WAL 必须成功才发布候选态；失败保留 pending，下一次物化仍能完整恢复。
            let payload = repair.payload()?;
            let seq = self.next_seq;
            self.append_checked(0, uid, persist::OP_SAVE_REPAIR, &payload)?;
            self.pending.entry(uid.to_owned()).or_default().push(
                PendingRecord::owned(seq, 0, persist::OP_SAVE_REPAIR, payload),
            );
            repair.apply(&mut state)?;
            tracing::warn!(shard = self.shard_id, uid, paths = ?repair.paths,
                "repaired player save fields; originals retained in dnExt.saveRepair");
        }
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

struct SnapshotCycle {
    cutoff: u64,
    todo: VecDeque<String>,
    started: Instant,
    written: SnapshotStats,
}
struct PlayerSnapshot {
    parts: Vec<(String, Vec<u8>)>,
    removed: Vec<String>,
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

impl ShardWorker {
    /// LRU 淘汰：持久化启用时将离开内存的分区写入状态库。
    pub(super) fn evict_lru(&mut self) -> Result<()> {
        let victim = if self.store.is_some() || self.evicted_deletes.len() < self.max_players {
            self.resident_order.first_key_value()
        } else {
            // With no disk spool, preserve deletions instead of dropping old client deltas.
            Some(self.resident_order.iter()
                .find(|(_, uid)| !self.players[uid.as_str()].player.has_pending_deletes())
                .context("in-memory shard pending deletion limit reached")?)
        };
        let Some((&seq, uid)) = victim else { return Ok(()) };
        let uid = uid.clone();
        if let Some(store) = self.store.as_mut() {
            store
                .save_evicted(&uid, &self.players[&uid].player)
                .with_context(|| format!("save evicted player {uid}"))?;
        }
        let mut worker = self.players.remove(&uid).expect("eviction victim is resident");
        if self.store.is_none() {
            if let Some(deletes) = worker.player.take_pending_deletes() {
                self.evicted_deletes.insert(uid.clone(), deletes);
            }
        }
        self.resident_order.remove(&seq);
        self.hot_order.remove(&seq);
        self.hot_players.remove(&uid);
        if self.store.is_none() {
            self.social_directory.remove(self.shard_id, &uid);
        }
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
        let context = replay::Context::from_resources(&self.resources);
        if let Err(err) = self.store.as_mut().expect("snapshot store was checked")
            .snapshot_some(&self.seed, &context, &mut self.players, true)
        {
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
