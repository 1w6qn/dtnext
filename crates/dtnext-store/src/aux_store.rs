use std::path::Path;

use anyhow::Result;
use redb::{Database, Durability, ReadableDatabase};

use crate::redb_backend::{open_database, scan_rows, AUX};

pub struct AuxStore {
    pub(super) db: Database,
}

impl AuxStore {
    pub fn open(path: &Path, cache: usize) -> Result<Self> {
        Ok(Self {
            db: open_database(path, cache, &[AUX])?,
        })
    }

    /// 非玩家数据读取。
    pub fn aux_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(AUX)?;
        Ok(table.get(key)?.map(|guard| guard.value().to_vec()))
    }

    /// 非玩家数据写入并立即 fsync（邮件等没有 WAL 重放兜底的数据必须用这个）。
    ///
    /// Durability::None 的提交在后续 Immediate 提交之前不落盘，kill -9 会整段丢失；
    /// 玩家分区行有 WAL 重放兜底，aux 行没有，所以对持久性有要求的 aux 写走本方法。
    pub fn aux_set_durable(&self, key: &str, value: &[u8]) -> Result<()> {
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::Immediate)?;
        {
            let mut table = txn.open_table(AUX)?;
            table.insert(key, value)?;
        }
        txn.commit()?;
        Ok(())
    }

    /// 同一事务写入业务行与索引，先删除再插入。
    pub fn aux_apply_durable(
        &self,
        upserts: &[(String, Vec<u8>)],
        removals: &[String],
    ) -> Result<()> {
        if upserts.is_empty() && removals.is_empty() {
            return Ok(());
        }
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::Immediate)?;
        {
            let mut table = txn.open_table(AUX)?;
            for key in removals {
                table.remove(key.as_str())?;
            }
            for (key, value) in upserts {
                table.insert(key.as_str(), value.as_slice())?;
            }
        }
        txn.commit()?;
        Ok(())
    }

    pub fn aux_remove_durable(&self, key: &str) -> Result<()> {
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::Immediate)?;
        txn.open_table(AUX)?.remove(key)?;
        txn.commit()?;
        Ok(())
    }

    /// 按前缀枚举非玩家数据（如 "pay:"、"social:"）。
    /// Resolve an index row and its target from the same read snapshot.
    pub fn aux_follow(&self, index: &str, target_prefix: &str) -> Result<Option<Vec<u8>>> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(AUX)?;
        let Some(pointer) = table.get(index)? else { return Ok(None) };
        let suffix = std::str::from_utf8(pointer.value())?;
        let target = format!("{target_prefix}{suffix}");
        let value = table.get(target.as_str())?.map(|row| row.value().to_vec());
        Ok(value)
    }

    pub fn aux_scan(&self, prefix: &str) -> Result<Vec<(String, Vec<u8>)>> {
        self.aux_scan_page(prefix, None, usize::MAX)
    }

    pub fn aux_scan_page(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<(String, Vec<u8>)>> {
        scan_rows(&self.db, AUX, prefix, after, limit)
    }
}
