mod auxiliary;
mod checkpoint;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use dtnext_ops::read_timing::Phase;
use dtnext_state::{ChangedPartitions, PlayerState};
use dtnext_store::wal::{self, AppendDurability, PendingRecord, WalWriter};
use dtnext_store::PlayerStore as PlayerDb;

use self::auxiliary::AuxProjection;
use self::checkpoint::SnapshotCycle;
use crate::commit::PlayerWrite;
use crate::partition_wal::{
    self, AuxRows, EncodedSnapshot, PendingState, SeedTemplate, AUX_NEXT, OP_AUX_ONLY,
};
use crate::{persist, PlayerSeed, ShardWorker};

/// 表项存续到快照或逐出成功。首次访问只消费未物化的帧，不清除待保存标记。
#[derive(Default)]
struct PendingPlayer {
    records: Vec<PendingRecord>,
    full: bool,
}

pub(super) struct ShardStore {
    // 分片生命周期内种子和内容包固定；只供无存档且无 WAL 的新账号使用。
    seed_template: Option<SeedTemplate>,
    pub(super) exchange_guard: Option<std::sync::Arc<crate::arkhub::ExchangeJournal>>,
    shard_id: u32,
    db: PlayerDb,
    aux: AuxProjection,
    pending: BTreeMap<String, PendingPlayer>,
    wal: WalWriter,
    encoder: partition_wal::Encoder,
    pub(super) request: Option<(&'static str, i64)>,
    /// 最近一次快照覆盖到的序号（< seq 的记录都已落库）。
    snapshot_seq: u64,
    last_snapshot_at: Instant,
    snapshot_failed_at: Option<Instant>,
    snapshot_cycle: Option<SnapshotCycle>,
    delta_epoch: [u8; 16],
}

pub(super) struct PreparedStore {
    db: PlayerDb,
    shard_id: u32,
    snapshot_seq: u64,
    aux_seq: u64,
    plan: wal::RecoveryPlan,
}

impl PreparedStore {
    pub(super) fn scan(dir: &Path, shard_id: usize, db: PlayerDb) -> Result<Self> {
        let snapshot_seq = dtnext_store::decode_seq(db.meta_get("snapshot_seq")?.as_deref())
            .context("read shard snapshot sequence")?
            .unwrap_or(0);
        let max_player_seq = db
            .max_player_seq()
            .context("read player baseline sequences")?;
        let aux_seq = dtnext_store::decode_seq(db.aux_get(AUX_NEXT)?.as_deref())?.unwrap_or(0);
        let plan = wal::RecoveryPlan::scan(dir, snapshot_seq, max_player_seq.max(aux_seq))?;
        Ok(Self {
            db,
            shard_id: shard_id as u32,
            snapshot_seq,
            aux_seq,
            plan,
        })
    }

    pub(super) fn player_ids(&self) -> Result<Vec<String>> {
        let mut ids = self.db.player_ids()?;
        ids.extend(self.plan.pending_uids(|op| op != OP_AUX_ONLY).cloned());
        Ok(ids)
    }

    pub(super) fn activate(self) -> Result<ShardStore> {
        let Self {
            db,
            shard_id,
            snapshot_seq,
            aux_seq,
            plan,
        } = self;
        let recovery = plan
            .activate()
            .with_context(|| format!("activate WAL for shard {shard_id}"))?;
        let aux = AuxProjection::recover(&recovery.pending, aux_seq)?;
        // 仅辅助行的 UID 负责分片路由，不能据此创建玩家。
        let pending = recovery
            .pending
            .into_iter()
            .filter_map(|(uid, mut records)| {
                records.retain(|row| row.operation() != OP_AUX_ONLY);
                (!records.is_empty()).then_some((
                    uid,
                    PendingPlayer {
                        records,
                        full: false,
                    },
                ))
            })
            .collect();
        tracing::info!(
            shard = shard_id,
            snapshot_seq,
            next_seq = recovery.wal.seq(),
            "recovered shard state"
        );
        Ok(ShardStore {
            aux,
            seed_template: None,
            exchange_guard: None,
            shard_id,
            db,
            pending,
            wal: recovery.wal,
            encoder: partition_wal::Encoder::default(),
            request: None,
            snapshot_seq,
            last_snapshot_at: Instant::now(),
            snapshot_failed_at: None,
            snapshot_cycle: None,
            delta_epoch: rand::random(),
        })
    }
}

impl ShardStore {
    pub(super) fn next_seq(&self) -> u64 {
        self.wal.seq()
    }

    pub(super) fn wal_usable(&self) -> bool {
        self.wal.is_open()
    }

    pub(super) fn sync_wal(&mut self) -> Result<()> {
        self.wal.sync_pending()
    }

    pub(super) fn wal_bytes(&self) -> Result<u64> {
        self.wal.segment_bytes()
    }

    pub(super) fn has_player(&self, uid: &str) -> Result<bool> {
        self.has_player_timed(uid, None)
    }

    pub(super) fn has_player_timed(&self, uid: &str, database: Option<&mut Phase>) -> Result<bool> {
        if self.pending.contains_key(uid) {
            return Ok(true);
        }
        Phase::observe(database, || self.db.has_player(uid))
    }

    /// 候选态提交不能吞掉追加错误：只有写入成功才能发布状态或确认待投递事件。
    pub(super) fn append_partitions(
        &mut self,
        uid: &str,
        write: PlayerWrite,
        partitions: ChangedPartitions,
    ) -> Result<()> {
        self.append_applied(
            uid,
            write,
            PendingState::Partitions { partitions },
            AuxRows::new(),
        )?;
        Ok(())
    }

    fn append_applied(
        &mut self,
        uid: &str,
        mut write: PlayerWrite,
        state: PendingState,
        mut aux: AuxRows,
    ) -> Result<PendingRecord> {
        anyhow::ensure!(
            self.wal_usable(),
            "WAL append disabled after an earlier failure; recovery required"
        );
        let op = write.operation;
        if op != persist::OP_ARKHUB_EXCHANGE_APPLY && !matches!(&state, PendingState::Auxiliary) {
            if let Some(journal) = self
                .exchange_guard
                .as_ref()
                .filter(|j| j.guards_player(uid))
            {
                let (full, changes) = state.guarded_values()?;
                journal.admit_player_write(uid, &changes, full)?;
            }
        }
        self.prepare_history(uid, &mut write, &state, &mut aux)?;
        let kind = state.frame_kind(!aux.is_empty())?;
        let full = matches!(state, PendingState::Snapshot { .. });
        let frame = self
            .encoder
            .encode_frame(wal::frame_prefix_len(uid)?, op, state, &aux)?;
        let record = self.wal.append_frame(write.now, uid, kind, frame, write.durability)?;
        self.aux.publish(self.wal.seq(), aux);
        if kind != OP_AUX_ONLY {
            if let Some(player) = self.pending.get_mut(uid) {
                player.full |= full;
            } else {
                self.pending.insert(
                    uid.to_owned(),
                    PendingPlayer {
                        full,
                        ..Default::default()
                    },
                );
            }
        }
        Ok(record)
    }

    pub(super) fn install_snapshot(
        &mut self,
        uid: &str,
        snapshot: EncodedSnapshot,
        resident: bool,
    ) -> Result<()> {
        self.append_snapshot(
            uid,
            persist::OP_SAVE_IMPORT,
            snapshot,
            resident,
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
        let record = self.append_applied(
            uid,
            PlayerWrite::new(0, op, durability),
            PendingState::Snapshot { snapshot },
            AuxRows::new(),
        )?;
        if !resident {
            self.pending
                .get_mut(uid)
                .expect("snapshot marked pending")
                .records
                .push(record);
        }
        Ok(())
    }

    // 逐出回执只用于本次服务进程内的交接。
    fn restore_evicted_delta(
        &self,
        uid: &str,
        state: &mut PlayerState,
        mut database: Option<&mut Phase>,
    ) -> Result<()> {
        let key = format!("pending-delta:{uid}");
        let Some(row) = Phase::observe(database.as_deref_mut(), || self.db.aux_get(&key))? else {
            return Ok(());
        };
        if let Some(body) = row.strip_prefix(self.delta_epoch.as_slice()) {
            state.restore_pending_delta(body)?;
        }
        Phase::observe(database, || self.db.aux_apply_durable(&[], &[key]))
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
        anyhow::ensure!(self.wal_usable(), "WAL writer failed; recovery required");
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
                self.append_snapshot(
                    uid,
                    persist::OP_GACHA_FRESH_ORIGIN,
                    snapshot,
                    false,
                    AppendDurability::Flush,
                )?;
                state
            }
        };
        self.restore_evicted_delta(uid, &mut state, database)?;
        if let Some(pending) = self.pending.get_mut(uid) {
            pending.records = Vec::new();
            if !pending.full && !state.has_persist_changes() {
                self.pending.remove(uid);
            }
        }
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
        let repaired = dtnext_rules::save_repair::initial_snapshot(&mut initial, package, uid)?;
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
        let records = self
            .pending
            .get(uid)
            .map(|player| player.records.as_slice())
            .unwrap_or_default();
        let (base_seq, state) = match loaded {
            Some((base_seq, parts)) => {
                let state = PlayerState::from_parts(parts)
                    .with_context(|| format!("rebuild state for uid {uid}"))?;
                (base_seq, Some(state))
            }
            None if records.is_empty() => return Ok(None),
            None => (0, None),
        };
        let (mut state, full) = partition_wal::restore(uid, state, records, base_seq)?;
        if full {
            self.pending
                .get_mut(uid)
                .expect("restored snapshot has pending records")
                .full = true;
        }
        state.clear_dirty();
        Ok(Some(state))
    }
}

impl ShardWorker {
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
