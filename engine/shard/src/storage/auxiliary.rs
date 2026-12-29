use std::collections::{BTreeMap, HashMap};

use anyhow::{ensure, Context, Result};
use dtnext_store::wal::{self, PendingRecord};
use dtnext_store::PlayerStore as PlayerDb;

use super::ShardStore;
use crate::partition_wal::{self, AuxRows, AUX_NEXT, OP_APPLIED_AUX, OP_AUX_ONLY};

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

    pub(super) fn changed_aux(&self, requested: AuxRows) -> Result<AuxRows> {
        let mut changed = AuxRows::new();
        for (key, value) in requested {
            ensure!(
                !key.is_empty() && key != AUX_NEXT,
                "invalid joint WAL auxiliary key"
            );
            let stored;
            let current = match self.aux.rows.get(&key) {
                Some(row) => row.as_ref(),
                None => {
                    stored = self.db.aux_get(&key)?;
                    stored.as_ref()
                }
            };
            if current != value.as_ref() {
                changed.insert(key, value);
            }
        }
        Ok(changed)
    }
}
