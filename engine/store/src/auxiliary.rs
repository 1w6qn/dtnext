use std::path::Path;

use anyhow::Result;
use redb::{Database, ReadableDatabase};

use crate::{
    backend::redb::{commit, get, open_database, scan_rows, AUX},
    player::WriteBatch,
};

pub struct AuxStore {
    db: Database,
}

impl AuxStore {
    pub fn open(path: &Path, cache: usize) -> Result<Self> {
        Ok(Self {
            db: open_database(path, cache, &[AUX])?,
        })
    }

    pub fn aux_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        get(&self.db, AUX, key)
    }

    /// 辅助数据没有玩家 WAL 兜底，需在返回前持久化。
    pub fn aux_set_durable(&self, key: &str, value: &[u8]) -> Result<()> {
        self.write(&[(key, value)], &[])
    }

    pub fn aux_remove_durable(&self, key: &str) -> Result<()> {
        self.write::<_, &[u8]>(&[], &[key])
    }

    /// 同一事务写入业务行与索引，先删除再插入。
    pub fn aux_apply_durable(
        &self,
        upserts: &[(String, Vec<u8>)],
        removals: &[String],
    ) -> Result<()> {
        self.write(upserts, removals)
    }

    fn write<K: AsRef<str>, V: AsRef<[u8]>>(
        &self,
        upserts: &[(K, V)],
        removals: &[K],
    ) -> Result<()> {
        if upserts.is_empty() && removals.is_empty() {
            return Ok(());
        }
        commit(
            &self.db,
            WriteBatch::Durable {
                snapshot: None,
                upserts,
                removals,
            },
        )
    }

    /// 索引和目标行必须来自同一个读事务。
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
