use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Mutex;

use std::time::{Duration, Instant};
use dtnext_ops::read_timing::Phase;

use anyhow::{Context, Result};
use dtnext_state::{ChangedPartitions, PlayerState};
use dtnext_config::ShardDatabase;
use dtnext_store::PlayerStore as PlayerDb;

use dtnext_store::wal::{self, AppendDurability, PendingRecord, WalWriter};

use crate::partition_wal::{self, EncodedSnapshot, PendingState, SeedTemplate, AuxRows, AUX_NEXT, OP_APPLIED, OP_APPLIED_AUX, OP_AUX_ONLY};
use crate::persist;
use crate::{PlayerSeed, PlayerWorker, ShardWorker};

// The WAL commits both halves. An optional DB projection can be retried without
// exposing a partially applied grant or re-running any game rule.
#[derive(Default)]
struct AuxProjection {
    rows: AuxRows,
    next: u64,
}

impl AuxProjection {
    fn recover(db: &PlayerDb, pending: &HashMap<String, Vec<PendingRecord>>) -> Result<Self> {
        let base = dtnext_store::decode_seq(db.aux_get(AUX_NEXT)?.as_deref())?.unwrap_or(0);
        let mut latest = std::collections::BTreeMap::<String, (u64, Option<Vec<u8>>)>::new();
        let mut next = base;
        for (uid, pending) in pending {
            for record in wal::selected_records(uid, pending, base, |op| matches!(op, OP_APPLIED_AUX | OP_AUX_ONLY)) {
                let record = record?;
                for (key, value) in partition_wal::auxiliary(&record)? {
                    // Shared indices may be updated by different players on this shard.
                    if latest.get(&key).is_none_or(|(seq, _)| *seq < record.seq) {
                        latest.insert(key, (record.seq, value));
                    }
                }
                next = next.max(record.seq.checked_add(1).context("WAL sequence overflow")?);
            }
        }
        Ok(Self { rows: latest.into_iter().map(|(k, (_, v))| (k, v)).collect(), next })
    }
}

pub(super) struct ShardStore {
    // 分片生命周期内种子和内容包固定；只供无存档且无 WAL 的新账号使用。
    seed_template: Option<SeedTemplate>,
    pub(super) exchange_guard: Option<std::sync::Arc<crate::arkhub::ExchangeJournal>>,
    shard_id: u32,
    db: PlayerDb,
    aux: Mutex<AuxProjection>,
    /// 快照之后、尚未物化进 players 的 WAL 记录位置（按 uid 分组）。
    pending: HashMap<String, Vec<PendingRecord>>,
    wal: WalWriter,
    encoder: partition_wal::Encoder,
    /// 追加失败后可能存在半条记录；在恢复扫描前禁止继续向该尾部写入。
    wal_failed: bool,
    /// 最近一次快照覆盖到的序号（< seq 的记录都已落库）。
    snapshot_seq: u64,
    last_snapshot_at: Instant,
    snapshot_failed_at: Option<Instant>,
    snapshot_cycle: Option<SnapshotCycle>,
    /// 自上次快照以来写过 WAL 的玩家（快照只落这些玩家的脏分区）。
    dirty: HashSet<String>,
    /// 需要写入完整基线的玩家，包括新账号和整档导入。
    full_save: HashSet<String>,
    delta_epoch: [u8; 16],
}

impl ShardStore {
    pub(super) fn validate_database(
        dir: &Path, backend: ShardDatabase, check_owner: impl Fn(&str) -> Result<()>,
    ) -> Result<()> {
        dtnext_store::validate_player_store_owners(dir, Some(&check_owner))?;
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
        wal::validate_directory_records(dir, |record| {
            check_owner(&record.uid)?;
            partition_wal::validate_record(record)
        })
    }
}

pub(super) struct PreparedStore {
    db: PlayerDb,
    shard_id: u32,
    snapshot_seq: u64,
    plan: wal::RecoveryPlan,
}

impl PreparedStore {
    pub(super) fn open(
        log_dir: &Path,
        shard_id: usize,
        cache_bytes: usize,
        backend: ShardDatabase,
    ) -> Result<Self> {
        let dir = log_dir.join(format!("shard-{shard_id}"));
        let opened = match backend {
            ShardDatabase::Redb => PlayerDb::redb(&dir.join(dtnext_store::PLAYER_DB_FILE), cache_bytes),
            ShardDatabase::Sqlite => PlayerDb::sqlite(&dir.join(dtnext_store::SQLITE_SHARD_FILE), cache_bytes),
        };
        let db = opened.with_context(|| format!("open {backend:?} shard database {}", dir.display()))?;
        let snapshot_seq = dtnext_store::decode_seq(db.meta_get("snapshot_seq")?.as_deref())
            .context("read shard snapshot sequence")?
            .unwrap_or(0);
        let max_player_seq = db.max_player_seq().context("read player baseline sequences")?;
        let aux_seq = dtnext_store::decode_seq(db.aux_get(AUX_NEXT)?.as_deref())?.unwrap_or(0);
        let plan = wal::RecoveryPlan::scan(&dir, snapshot_seq, max_player_seq.max(aux_seq))?;
        Ok(Self { db, shard_id: shard_id as u32, snapshot_seq, plan })
    }

    pub(super) fn player_ids(&self) -> Result<Vec<String>> {
        let mut ids = self.db.player_ids()?;
        ids.extend(self.plan.pending_uids(|op| op != OP_AUX_ONLY).cloned());
        Ok(ids)
    }

    pub(super) fn activate(self) -> Result<ShardStore> {
        let Self { db, shard_id, snapshot_seq, plan } = self;
        let mut recovery = plan.activate().with_context(|| format!("activate WAL for shard {shard_id}"))?;
        tracing::info!(
            shard = shard_id,
            snapshot_seq,
            next_seq = recovery.wal.seq(),
            "recovered shard state"
        );
        let aux = AuxProjection::recover(&db, &recovery.pending)?;
        // The UID routes a mailbox/backup command; it does not create an account.
        recovery.pending.retain(|_, records| {
            records.retain(|record| record.operation() != OP_AUX_ONLY);
            !records.is_empty()
        });
        Ok(ShardStore {
            aux: Mutex::new(aux),
            seed_template: None,
            exchange_guard: None,
            shard_id,
            db,
            pending: recovery.pending,
            wal: recovery.wal,
            encoder: partition_wal::Encoder::default(),
            wal_failed: false,
            snapshot_seq,
            last_snapshot_at: Instant::now(),
            snapshot_failed_at: None,
            snapshot_cycle: None,
            dirty: HashSet::new(),
            full_save: HashSet::new(),
            delta_epoch: rand::random(),
        })
    }
}

impl ShardStore {
    pub(super) fn next_seq(&self) -> u64 {
        self.wal.seq()
    }

    pub(super) fn wal_usable(&self) -> bool {
        !self.wal_failed
    }

    pub(super) fn sync_wal(&mut self) -> Result<()> {
        anyhow::ensure!(!self.wal_failed, "WAL disabled after an earlier failure; recovery required");
        self.wal.sync_pending().inspect_err(|_| self.wal_failed = true)
    }

    pub(super) fn wal_bytes(&self) -> Result<u64> {
        self.wal.segment_bytes()
    }

    pub(super) fn has_player(&self, uid: &str) -> Result<bool> {
        self.has_player_timed(uid, None)
    }

    pub(super) fn has_player_timed(&self, uid: &str, database: Option<&mut Phase>) -> Result<bool> {
        if self.pending.contains_key(uid) { return Ok(true); }
        Phase::observe(database, || self.db.has_player(uid))
    }

    pub(super) fn aux_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let projection = self.aux.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(value) = projection.rows.get(key) { return Ok(value.clone()); }
        self.db.aux_get(key)
    }

    pub(super) fn aux_set(&self, key: &str, value: &[u8]) -> Result<()> {
        self.aux_apply_durable(&[(key.to_owned(), value.to_vec())], &[])
    }

    pub(super) fn aux_apply_durable(&self, upserts: &[(String, Vec<u8>)], removals: &[String]) -> Result<()> {
        anyhow::ensure!(!upserts.iter().any(|(key, _)| key == AUX_NEXT) && !removals.iter().any(|k| k == AUX_NEXT),
            "reserved shard auxiliary watermark");
        let mut projection = self.aux.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if projection.rows.is_empty() {
            return if upserts.is_empty() && removals.is_empty() { Ok(()) } else { self.db.aux_apply_durable(upserts, removals) };
        }
        // Commit pending WAL projections and this newer AUX-only write together so
        // recovery cannot overwrite the latter after a crash.
        let mut merged = projection.rows.clone();
        for key in removals { merged.insert(key.clone(), None); }
        // Both backends delete first, then upsert, including when a key is in both lists.
        merged.extend(upserts.iter().map(|(key, value)| (key.clone(), Some(value.clone()))));
        let mut puts = vec![(AUX_NEXT.to_owned(), projection.next.to_le_bytes().to_vec())];
        let mut deletes = Vec::new();
        for (key, value) in merged {
            match value { Some(value) => puts.push((key, value)), None => deletes.push(key) }
        }
        self.db.aux_apply_durable(&puts, &deletes)?;
        projection.rows.clear();
        Ok(())
    }

    /// 候选态提交不能吞掉追加错误：只有写入成功才能发布状态或确认待投递事件。
    pub(super) fn append_with_durability(
        &mut self,
        ts: i64,
        uid: &str,
        op: u16,
        partitions: ChangedPartitions,
        durability: AppendDurability,
    ) -> Result<()> {
        self.append_applied(ts, uid, op, PendingState::Partitions { partitions }, durability, &AuxRows::new())?;
        Ok(())
    }

    fn append_applied(
        &mut self,
        ts: i64,
        uid: &str,
        op: u16,
        state: PendingState,
        durability: AppendDurability,
        aux: &AuxRows,
    ) -> Result<&[u8]> {
        if self.wal_failed {
            anyhow::bail!("WAL append disabled after an earlier failure; recovery required");
        }
        if op != persist::OP_ARKHUB_EXCHANGE_APPLY && !matches!(&state, PendingState::Auxiliary) {
            if let Some(journal) = self.exchange_guard.as_ref().filter(|j| j.guards_player(uid)) {
                let (full, changes) = state.guarded_values()?;
                journal.admit_player_write(uid, &changes, full)?;
            }
        }
        let kind = match &state {
            PendingState::Auxiliary => OP_AUX_ONLY,
            _ if aux.is_empty() => OP_APPLIED,
            _ => OP_APPLIED_AUX,
        };
        let frame = self.encoder.encode_frame(wal::frame_prefix_len(uid)?, op, state, aux)?;
        let payload = match self.wal.append_frame(ts, uid, kind, frame, durability) {
            Ok(payload) => payload,
            Err(err) => {
                self.wal_failed = true;
                return Err(err);
            }
        };
        if kind != OP_AUX_ONLY { self.dirty.insert(uid.to_string()); }
        Ok(payload)
    }

    pub(super) fn append_save_import(
        &mut self,
        uid: &str,
        payload: Vec<u8>,
        resident: bool,
    ) -> Result<()> {
        let snapshot = dtnext_json::from_slice(&payload).context("invalid imported snapshot")?;
        let snapshot = EncodedSnapshot::new(snapshot)?;
        self.append_snapshot(uid, persist::OP_SAVE_IMPORT, snapshot, resident, AppendDurability::Sync)
    }

    pub(super) fn append_prepared_template(
        &mut self,
        uid: &str,
        snapshot: EncodedSnapshot,
    ) -> Result<()> {
        self.append_snapshot(
            uid,
            persist::OP_SAVE_IMPORT,
            snapshot,
            true,
            AppendDurability::Sync,
        )
    }

    fn append_snapshot(
        &mut self,
        uid: &str,
        op: u16,
        snapshot: EncodedSnapshot,
        resident: bool,
        durability: AppendDurability,
    ) -> Result<()> {
        let seq = self.wal.seq();
        let payload = self.append_applied(0, uid, op, PendingState::Snapshot { snapshot }, durability, &AuxRows::new())?;
        if resident {
            self.full_save.insert(uid.to_owned());
        } else {
            let payload = payload.to_vec();
            self.pending
                .entry(uid.to_owned())
                .or_default()
                .push(PendingRecord::owned(seq, OP_APPLIED, payload));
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

    pub(super) fn commit_player_aux(
        &mut self, uid: &str, current: &mut PlayerState, candidate: &mut PlayerState,
        rows: &[(String, Vec<u8>)],
    ) -> Result<()> {
        self.commit_player_aux_for(uid, persist::OP_PLAYER_AUX, current, candidate, rows)
    }

    pub(super) fn commit_player_aux_for(
        &mut self, uid: &str, operation: u16, current: &mut PlayerState, candidate: &mut PlayerState,
        rows: &[(String, Vec<u8>)],
    ) -> Result<()> {
        let partitions = candidate.changed_partitions(current, partition_wal::PARTITION_DEPTH)?;
        let rows = self.changed_aux(rows, &[])?;
        if partitions.is_empty() && rows.is_empty() { return Ok(()); }
        self.commit_joint(uid, operation, PendingState::Partitions { partitions }, rows)
    }

    pub(super) fn restore_operator_backup(
        &mut self, uid: &str, replacement: &mut PlayerState, rows: &[(String, Vec<u8>)],
    ) -> Result<()> {
        let snapshot = EncodedSnapshot::new(dtnext_json::from_slice(&replacement.storage_bytes())?)?;
        let rows = self.changed_aux(rows, &[])?;
        self.commit_joint(uid, persist::OP_SAVE_IMPORT, PendingState::Snapshot { snapshot }, rows)?;
        self.full_save.insert(uid.to_owned());
        Ok(())
    }

    pub(super) fn commit_aux_only(&mut self, uid: &str, rows: &[(String, Vec<u8>)], removals: &[String]) -> Result<()> {
        let changed = self.changed_aux(rows, removals)?;
        if changed.is_empty() { return Ok(()); }
        self.commit_joint(uid, persist::OP_PLAYER_AUX, PendingState::Auxiliary, changed)
    }

    fn changed_aux(&self, rows: &[(String, Vec<u8>)], removals: &[String]) -> Result<AuxRows> {
        let mut requested = std::collections::BTreeMap::new();
        for key in removals { requested.insert(key, None); }
        for (key, value) in rows { requested.insert(key, Some(value)); }
        let mut changed = AuxRows::new();
        for (key, value) in requested {
            anyhow::ensure!(!key.is_empty() && key != AUX_NEXT, "invalid joint WAL auxiliary key");
            if self.aux_get(key)?.as_ref() != value {
                changed.insert(key.clone(), value.cloned());
            }
        }
        Ok(changed)
    }

    fn commit_joint(&mut self, uid: &str, operation: u16, state: PendingState, rows: AuxRows) -> Result<()> {
        self.append_applied(0, uid, operation, state, AppendDurability::Sync, &rows)?;
        if !rows.is_empty() {
            let projection = self.aux.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
            projection.next = self.wal.seq();
            projection.rows.extend(rows);
            // Already committed. If the secondary projection fails, reads still see the WAL result.
            if let Err(error) = self.aux_apply_durable(&[], &[]) {
                tracing::warn!(shard = self.shard_id, %error, "deferred committed WAL auxiliary projection");
            }
        }
        Ok(())
    }

    fn save_evicted(&mut self, uid: &str, state: &mut PlayerState) -> Result<()> {
        let pending = state.encode_pending_delta()?;
        if pending.is_none() && !self.dirty.contains(uid) && !self.full_save.contains(uid)
            && state.persist_dirty_partitions().is_empty()
        {
            return Ok(());
        }
        let rows = pending.map(|body| {
            let mut row = self.delta_epoch.to_vec();
            row.extend(body);
            (format!("pending-delta:{uid}"), row)
        });
        // Eviction is a checkpoint of already committed records, not a player mutation.
        let snapshot = self.prepare_snapshot(uid, state, false)?;
        self.db.save_player_and_aux_durable(uid, self.wal.seq(), &snapshot.parts, &snapshot.removed, rows.as_slice())?;
        state.acknowledge_snapshot();
        self.dirty.remove(uid);
        self.full_save.remove(uid);
        Ok(())
    }

    // The row is a handoff for this service run, not a delta for a later login.
    fn restore_evicted_delta(&self, uid: &str, state: &mut PlayerState, mut database: Option<&mut Phase>) -> Result<()> {
        let key = format!("pending-delta:{uid}");
        let Some(row) = Phase::observe(database.as_deref_mut(), || self.db.aux_get(&key))? else { return Ok(()) };
        if let Some(body) = row.strip_prefix(self.delta_epoch.as_slice()) {
            state.restore_pending_delta(body)?;
        }
        Phase::observe(database, || self.db.aux_apply_durable(&[], &[key]))
    }

    fn prepare_snapshot(&mut self, uid: &str, state: &PlayerState, replace: bool) -> Result<PlayerSnapshot> {
        let full = replace || self.full_save.contains(uid);
        let removed = if full { self.removed_partitions(uid, state)? } else { Vec::new() };
        let parts = state.snapshot_partitions(full);
        // 普通快照也可能被其他事务提前刷盘；写入 next_seq 前必须先同步应用日志。
        if !parts.is_empty() || !removed.is_empty() {
            self.sync_wal()?;
        }
        Ok(PlayerSnapshot { parts, removed })
    }

    fn has_snapshot_work(&self) -> bool {
        self.snapshot_cycle.is_some() || self.wal.seq() != self.snapshot_seq
            || !self.dirty.is_empty() || !self.pending.is_empty()
    }

    fn snapshot_due(&self, interval: Duration) -> bool {
        if self.wal_failed || self.snapshot_failed_at.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return false;
        }
        self.snapshot_cycle.is_some()
            || (self.has_snapshot_work() && self.last_snapshot_at.elapsed() >= interval)
    }

    /// 固定检查点和成员，避免持续写入推迟快照。单玩家事务和刷盘不可拆分。
    fn advance_snapshot(
        &mut self,
        players: &mut HashMap<String, PlayerWorker>,
        mode: SnapshotMode,
    ) -> Result<()> {
        anyhow::ensure!(!self.wal_failed, "snapshot disabled after WAL failure; recovery required");
        if self.snapshot_cycle.is_none() {
            let todo = self.dirty.iter().chain(self.pending.keys()).cloned()
                .collect::<BTreeSet<_>>().into_iter().collect();
            self.snapshot_cycle = Some(SnapshotCycle {
                cutoff: self.wal.seq(),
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
                    let state = self.restore_player(&uid, None)?
                        .with_context(|| format!("missing pending player {uid} at checkpoint"))?;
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
            if mode == SnapshotMode::Periodic
                && (processed >= SNAPSHOT_PLAYERS_PER_TURN || turn.elapsed() >= SNAPSHOT_TURN_BUDGET)
            {
                break;
            }
        }
        let cycle = self.snapshot_cycle.as_ref().expect("snapshot cycle");
        if !cycle.todo.is_empty() {
            return Ok(());
        }

        // 新写入留在下一轮，不能按当前 WAL 尾部回收日志。
        let seq = cycle.cutoff;
        self.sync_wal()?;
        self.aux_apply_durable(&[], &[])?;
        self.db.flush_durable(seq)?;
        self.wal.checkpoint(seq)?;
        self.snapshot_seq = seq;
        self.last_snapshot_at = Instant::now();
        self.snapshot_failed_at = None;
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
        Ok(())
    }

    fn snapshot(
        &mut self,
        players: &mut HashMap<String, PlayerWorker>,
    ) -> Result<()> {
        // 先完成进行中的周期，再覆盖该周期开始后的写入。
        while self.has_snapshot_work() {
            self.advance_snapshot(players, SnapshotMode::Drain)?;
        }
        Ok(())
    }
    fn write_snapshot_player(
        &mut self,
        uid: &str,
        state: &PlayerState,
        written: &mut SnapshotStats,
    ) -> Result<()> {
        let snapshot = self.prepare_snapshot(uid, state, false)?;
        if snapshot.parts.is_empty() && snapshot.removed.is_empty() {
            return Ok(());
        }
        self.db.save_player(uid, self.wal.seq(), &snapshot.parts, &snapshot.removed)?;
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

    fn close(mut self) -> Result<()> {
        anyhow::ensure!(!self.wal_failed, "earlier WAL append failed; recovery required");
        self.wal.close()
    }

    pub(super) fn materialize(
        &mut self,
        seed: &PlayerSeed,
        package: Option<&dtnext_data::Package>,
        uid: &str,
        mut database: Option<&mut Phase>,
    ) -> Result<PlayerState> {
        let mut state = match self.restore_player(uid, database.as_deref_mut())? {
            Some(state) => state,
            None => {
                let snapshot = self.initial_snapshot(seed, package, uid)?;
                let state = snapshot.player()?;
                // 保留首帧直到物化完成，后续步骤失败时仍可从 WAL 恢复。
                self.append_snapshot(uid, persist::OP_GACHA_FRESH_ORIGIN, snapshot, false, AppendDurability::Flush)?;
                self.full_save.insert(uid.to_owned());
                state
            }
        };
        self.restore_evicted_delta(uid, &mut state, database)?;
        self.pending.remove(uid);
        Ok(state)
    }

    fn initial_snapshot(
        &mut self,
        seed: &PlayerSeed,
        package: Option<&dtnext_data::Package>,
        uid: &str,
    ) -> Result<EncodedSnapshot> {
        if let Some(template) = &self.seed_template {
            if let Some(snapshot) = template.instantiate(uid)? {
                return Ok(snapshot);
            }
        }
        let mut initial = seed.instantiate();
        let repaired = dtnext_rules::save_repair::initial_snapshot(
            &mut initial, package, uid,
        )?;
        let snapshot = EncodedSnapshot::new(repaired.snapshot)?;
        if repaired.seed_uid.as_deref() != Some(uid) {
            self.seed_template = SeedTemplate::new(&snapshot, repaired.seed_uid)?;
        }
        Ok(snapshot)
    }

    fn restore_player(
        &mut self,
        uid: &str,
        database: Option<&mut Phase>,
    ) -> Result<Option<PlayerState>> {
        let loaded = Phase::observe(database, || self.db.load_player(uid))
            .with_context(|| format!("load state rows for uid {uid}"))?;
        let records = self.pending.get(uid).map(Vec::as_slice).unwrap_or_default();
        let (base_seq, state) = match loaded {
            Some((base_seq, parts)) => {
                let state = PlayerState::from_parts(parts).with_context(|| format!("rebuild state for uid {uid}"))?;
                (base_seq, Some(state))
            }
            None if records.is_empty() => return Ok(None),
            None => (0, None),
        };
        let (mut state, full_save) = partition_wal::restore(uid, state, wal::pending_records(uid, records, base_seq))?;
        if full_save {
            self.full_save.insert(uid.to_owned());
        }
        state.clear_dirty();
        // 只读请求也可能首次物化并重放日志。快照按分片 dirty 集合枚举玩家，
        // 仅保留分区脏位不足以保存重放结果，随后回收 WAL 会丢失这些修改。
        if self.full_save.contains(uid) || !state.persist_dirty_partitions().is_empty() {
            self.dirty.insert(uid.to_string());
        }
        Ok(Some(state))
    }
}

const SNAPSHOT_PLAYERS_PER_TURN: usize = 4;
const SNAPSHOT_TURN_BUDGET: Duration = Duration::from_millis(2);

#[derive(PartialEq, Eq)]
enum SnapshotMode {
    Periodic,
    Drain,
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
                .save_evicted(&uid, &mut self.players.get_mut(&uid).expect("resident player").player)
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
        let (Some(store), Some(interval)) = (self.store.as_mut(), self.snapshot_interval) else {
            return;
        };
        if !store.snapshot_due(interval) {
            return;
        }
        if let Err(err) = store.advance_snapshot(&mut self.players, SnapshotMode::Periodic) {
            // 保留本轮进度，但不要让每条玩家请求都重试失败的磁盘操作。
            store.snapshot_failed_at = Some(Instant::now());
            tracing::warn!(shard = store.shard_id, error = %err, "shard snapshot failed");
        }
    }

    pub(super) fn snapshot(&mut self) -> Result<()> {
        let Some(store) = self.store.as_mut() else {
            return Ok(());
        };
        store.snapshot(&mut self.players)
    }

    pub(super) fn shutdown(&mut self) -> Result<()> {
        let snapshot = self.snapshot();
        if snapshot.is_ok() {
            if let Some(store) = self.store.as_mut() {
                store.compact();
            }
        }
        // 快照失败时仍要尝试同步 WAL，区分可从日志恢复与耐久性未知。
        match (snapshot, self.close()) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(error), Ok(())) => Err(error.context("final snapshot failed, WAL synced")),
            (Ok(()), Err(error)) => Err(error.context("WAL close failed")),
            (Err(snapshot), Err(wal)) => {
                anyhow::bail!("final snapshot failed ({snapshot:#}), WAL close failed ({wal:#})")
            }
        }
    }

    pub(super) fn close(&mut self) -> Result<()> {
        if let Some(store) = self.store.take() {
            store.close()?;
        }
        Ok(())
    }
}
