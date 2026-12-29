use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use dtnext_state::PlayerState;

use super::ShardStore;
use crate::{PlayerWorker, ShardWorker};

const SNAPSHOT_PLAYERS_PER_TURN: usize = 4;
const SNAPSHOT_TURN_BUDGET: Duration = Duration::from_millis(2);
const REQUEST_TURN_BUDGET: Duration = Duration::from_millis(6);

#[derive(PartialEq, Eq)]
enum SnapshotMode {
    Periodic,
    Drain,
}

pub(super) struct SnapshotCycle {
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

impl SnapshotCycle {
    fn start(store: &ShardStore) -> Self {
        Self {
            cutoff: store.wal.seq(),
            todo: store.pending.keys().cloned().collect(),
            started: Instant::now(),
            written: SnapshotStats::default(),
        }
    }

    fn step(
        &mut self,
        store: &mut ShardStore,
        players: &mut HashMap<String, PlayerWorker>,
        mode: SnapshotMode,
    ) -> Result<bool> {
        let start = Instant::now();
        let mut processed = 0;
        while let Some(uid) = self.todo.front() {
            store.checkpoint_player(uid, players.get_mut(uid), &mut self.written)?;
            // 单玩家事务成功后才出队。失败重试仍从同一个 UID 开始。
            self.todo.pop_front();
            processed += 1;
            if mode == SnapshotMode::Periodic
                && (processed >= SNAPSHOT_PLAYERS_PER_TURN
                    || start.elapsed() >= SNAPSHOT_TURN_BUDGET)
            {
                break;
            }
        }
        if !self.todo.is_empty() {
            return Ok(false);
        }

        // 本轮只回收开始时的水位。期间新增的记录可能已经落库，也可能仍在下一轮队列中。
        store.sync_wal()?;
        store.aux.flush(&store.db)?;
        store.db.flush_durable(self.cutoff)?;
        store.wal.checkpoint(self.cutoff)?;
        store.snapshot_seq = self.cutoff;
        store.last_snapshot_at = Instant::now();
        store.snapshot_failed_at = None;
        tracing::info!(
            shard = store.shard_id,
            seq = self.cutoff,
            players = self.written.players,
            partitions = self.written.partitions,
            bytes = self.written.bytes,
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "shard state store snapshot written"
        );
        Ok(true)
    }
}

impl ShardStore {
    fn prepare_snapshot(&mut self, uid: &str, state: &PlayerState) -> Result<PlayerSnapshot> {
        let full = self.pending.get(uid).is_some_and(|pending| pending.full);
        let removed = if full {
            let incoming: HashSet<_> = state.partition_keys().collect();
            self.db
                .partition_keys(uid)?
                .into_iter()
                .filter(|key| !incoming.contains(key.as_str()))
                .collect()
        } else {
            Vec::new()
        };
        let parts = state.snapshot_partitions(full);
        // 普通快照也可能被其他事务提前刷盘；写入 next_seq 前必须先同步应用日志。
        if !parts.is_empty() || !removed.is_empty() {
            self.sync_wal()?;
        }
        Ok(PlayerSnapshot { parts, removed })
    }

    pub(crate) fn save_evicted(&mut self, uid: &str, state: &PlayerState) -> Result<()> {
        let pending = state.encode_pending_delta()?;
        if pending.is_none() && !self.pending.contains_key(uid) && !state.has_persist_changes() {
            return Ok(());
        }
        let rows = pending.map(|body| {
            let mut row = Vec::with_capacity(self.delta_epoch.len() + body.len());
            row.extend_from_slice(&self.delta_epoch);
            row.extend_from_slice(&body);
            (format!("pending-delta:{uid}"), row)
        });
        let snapshot = self.prepare_snapshot(uid, state)?;
        self.db.save_player_and_aux_durable(
            uid,
            self.wal.seq(),
            &snapshot.parts,
            &snapshot.removed,
            rows.as_slice(),
        )?;
        self.pending.remove(uid);
        Ok(())
    }

    fn checkpoint_player(
        &mut self,
        uid: &str,
        resident: Option<&mut PlayerWorker>,
        written: &mut SnapshotStats,
    ) -> Result<()> {
        if let Some(player) = resident {
            self.write_snapshot_player(uid, &player.player, written)
                .with_context(|| format!("save player {uid} partitions"))?;
            player.player.acknowledge_snapshot();
        } else if self.pending.contains_key(uid) {
            // 逐出时已耐久保存的玩家无需再次物化。
            let state = self
                .restore_player(uid, None)?
                .with_context(|| format!("missing pending player {uid} at checkpoint"))?;
            self.write_snapshot_player(uid, &state, written)
                .with_context(|| format!("save pending player {uid} partitions"))?;
        }
        self.pending.remove(uid);
        Ok(())
    }

    fn write_snapshot_player(
        &mut self,
        uid: &str,
        state: &PlayerState,
        written: &mut SnapshotStats,
    ) -> Result<()> {
        let snapshot = self.prepare_snapshot(uid, state)?;
        if snapshot.parts.is_empty() && snapshot.removed.is_empty() {
            return Ok(());
        }
        self.db
            .save_player(uid, self.wal.seq(), &snapshot.parts, &snapshot.removed)?;
        written.players += 1;
        written.partitions += snapshot.parts.len();
        written.bytes += snapshot
            .parts
            .iter()
            .map(|(_, bytes)| bytes.len())
            .sum::<usize>();
        Ok(())
    }

    fn has_snapshot_work(&self) -> bool {
        self.snapshot_cycle.is_some()
            || self.wal.seq() != self.snapshot_seq
            || !self.pending.is_empty()
    }

    fn snapshot_due(&self, interval: Duration) -> bool {
        if !self.wal_usable()
            || self
                .snapshot_failed_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
        {
            return false;
        }
        self.snapshot_cycle.is_some()
            || (self.has_snapshot_work() && self.last_snapshot_at.elapsed() >= interval)
    }

    fn advance_snapshot(
        &mut self,
        players: &mut HashMap<String, PlayerWorker>,
        mode: SnapshotMode,
    ) -> Result<()> {
        anyhow::ensure!(
            self.wal_usable(),
            "snapshot disabled after WAL failure; recovery required"
        );
        let mut cycle = self
            .snapshot_cycle
            .take()
            .unwrap_or_else(|| SnapshotCycle::start(self));
        let result = cycle.step(self, players, mode);
        if !matches!(result, Ok(true)) {
            self.snapshot_cycle = Some(cycle);
        }
        result.map(|_| ())
    }

    fn snapshot(&mut self, players: &mut HashMap<String, PlayerWorker>) -> Result<()> {
        // 先完成进行中的周期，再覆盖该周期开始后的写入。
        while self.has_snapshot_work() {
            self.advance_snapshot(players, SnapshotMode::Drain)?;
        }
        Ok(())
    }
}

impl ShardWorker {
    /// 返回下一批快照最迟应开始的时刻，持续有请求时也能推进检查点。
    pub(crate) fn maybe_snapshot(&mut self) -> Option<Instant> {
        let store = self.store.as_mut()?;
        let interval = self.snapshot_interval?;
        if !store.snapshot_due(interval) {
            return None;
        }
        if let Err(err) = store.advance_snapshot(&mut self.players, SnapshotMode::Periodic) {
            // 保留本轮进度，但不要让每条玩家请求都重试失败的磁盘操作。
            store.snapshot_failed_at = Some(Instant::now());
            tracing::warn!(shard = store.shard_id, error = %err, "shard snapshot failed");
            return None;
        }
        store
            .snapshot_cycle
            .as_ref()
            .map(|_| Instant::now() + REQUEST_TURN_BUDGET)
    }

    pub(crate) fn snapshot(&mut self) -> Result<()> {
        let Some(store) = self.store.as_mut() else {
            return Ok(());
        };
        store.snapshot(&mut self.players)
    }
}
