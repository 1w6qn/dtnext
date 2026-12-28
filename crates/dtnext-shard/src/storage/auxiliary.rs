use std::collections::{BTreeMap, HashMap};

use anyhow::{ensure, Context, Result};
use dtnext_state::PlayerState;
use dtnext_store::wal::{self, PendingRecord};
use dtnext_store::PlayerStore as PlayerDb;

use super::ShardStore;
use crate::commit::PlayerWrite;
use crate::partition_wal::{
    self, AuxRows, EncodedSnapshot, PendingState, AUX_NEXT, OP_APPLIED_AUX, OP_AUX_ONLY,
};
use crate::persist;

// WAL 已提交的辅助行在数据库写入成功前仍是分片读取的权威版本。
pub(super) struct AuxProjection {
    rows: AuxRows,
    next: u64,
}

impl AuxProjection {
    pub(super) fn publish(&mut self, next: u64, rows: AuxRows) {
        if !rows.is_empty() {
            self.next = next;
            self.rows.extend(rows);
        }
    }

    pub(super) fn recover(
        pending: &HashMap<String, Vec<PendingRecord>>,
        base: u64,
    ) -> Result<Self> {
        let mut latest = BTreeMap::<String, (u64, Option<Vec<u8>>)>::new();
        let mut next = base;
        for (uid, records) in pending {
            let with_aux = |op| matches!(op, OP_APPLIED_AUX | OP_AUX_ONLY);
            wal::visit_pending(uid, records, base, with_aux, |record| {
                // 多个玩家可能更新同一个索引，以 WAL 序号决定最终值。
                for (key, value) in partition_wal::auxiliary(&record)? {
                    if latest.get(&key).is_none_or(|(seq, _)| *seq < record.seq) {
                        latest.insert(key, (record.seq, value));
                    }
                }
                next = next.max(record.seq.checked_add(1).context("WAL sequence overflow")?);
                Ok(())
            })?;
        }
        let rows = latest
            .into_iter()
            .map(|(key, (_, value))| (key, value))
            .collect();
        Ok(Self { rows, next })
    }

    pub(super) fn flush(&mut self, db: &PlayerDb) -> Result<()> {
        if self.rows.is_empty() {
            return Ok(());
        }
        let next = self.next.to_le_bytes();
        let mut puts = vec![(AUX_NEXT, next.as_slice())];
        let mut deletes = Vec::new();
        for (key, value) in &self.rows {
            match value {
                Some(value) => puts.push((key.as_str(), value.as_slice())),
                None => deletes.push(key.as_str()),
            }
        }
        db.aux_apply_borrowed(&puts, &deletes)?;
        self.rows.clear();
        Ok(())
    }
}

impl ShardStore {
    pub(crate) fn aux_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        match self.aux.rows.get(key) {
            Some(value) => Ok(value.clone()),
            None => self.db.aux_get(key),
        }
    }

    pub(crate) fn commit_player_aux(
        &mut self,
        uid: &str,
        current: &mut PlayerState,
        candidate: &mut PlayerState,
        rows: &[(String, Vec<u8>)],
    ) -> Result<()> {
        self.commit_player_aux_for(uid, PlayerWrite::joint(0, persist::OP_PLAYER_AUX), current, candidate, rows)
    }

    pub(crate) fn commit_player_aux_for(
        &mut self,
        uid: &str,
        write: PlayerWrite,
        current: &mut PlayerState,
        candidate: &mut PlayerState,
        rows: &[(String, Vec<u8>)],
    ) -> Result<()> {
        let partitions = candidate.changed_partitions(current, partition_wal::PARTITION_DEPTH)?;
        let rows = self.changed_aux(rows, &[])?;
        let state = if partitions.is_empty() {
            if rows.is_empty() {
                return Ok(());
            }
            PendingState::Auxiliary
        } else {
            PendingState::Partitions { partitions }
        };
        self.commit_joint(uid, write, state, rows)
    }

    pub(crate) fn restore_operator_backup(
        &mut self,
        uid: &str,
        replacement: &mut PlayerState,
        rows: &[(String, Vec<u8>)],
    ) -> Result<()> {
        let snapshot = EncodedSnapshot::from_player(replacement)?;
        let rows = self.changed_aux(rows, &[])?;
        self.commit_joint(
            uid,
            PlayerWrite::joint(0, persist::OP_SAVE_IMPORT),
            PendingState::Snapshot { snapshot },
            rows,
        )
    }

    pub(crate) fn commit_aux_only(
        &mut self,
        uid: &str,
        rows: &[(String, Vec<u8>)],
        removals: &[String],
    ) -> Result<()> {
        let changed = self.changed_aux(rows, removals)?;
        if changed.is_empty() {
            return Ok(());
        }
        self.commit_joint(
            uid,
            PlayerWrite::joint(0, persist::OP_PLAYER_AUX),
            PendingState::Auxiliary,
            changed,
        )
    }

    fn changed_aux(&self, rows: &[(String, Vec<u8>)], removals: &[String]) -> Result<AuxRows> {
        let mut requested = BTreeMap::new();
        for key in removals {
            requested.insert(key, None);
        }
        for (key, value) in rows {
            requested.insert(key, Some(value));
        }
        let mut changed = AuxRows::new();
        for (key, value) in requested {
            ensure!(
                !key.is_empty() && key != AUX_NEXT,
                "invalid joint WAL auxiliary key"
            );
            let stored;
            let current = match self.aux.rows.get(key) {
                Some(row) => row.as_ref(),
                None => {
                    stored = self.db.aux_get(key)?;
                    stored.as_ref()
                }
            };
            if current != value {
                changed.insert(key.clone(), value.cloned());
            }
        }
        Ok(changed)
    }

    fn commit_joint(
        &mut self,
        uid: &str,
        write: PlayerWrite,
        state: PendingState,
        rows: AuxRows,
    ) -> Result<()> {
        let flush = !rows.is_empty();
        self.append_applied(uid, write, state, rows)?;
        if flush {
            if let Err(error) = self.aux.flush(&self.db) {
                tracing::warn!(shard = self.shard_id, %error, "deferred committed WAL auxiliary projection");
            }
        }
        Ok(())
    }
}
