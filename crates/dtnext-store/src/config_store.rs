use std::path::Path;

use anyhow::Result;
use redb::{Database, Durability, ReadableDatabase, ReadableTable, TableDefinition};

use crate::redb_backend::{open_database, scan_rows, RowTable};

const CONFIG: RowTable = TableDefinition::new("config");

pub struct ConfigStore {
    db: Database,
}

pub enum ConfigWrite<T> {
    IfMissing(T),
    Replace(T),
}

impl ConfigStore {
    pub fn open(path: &Path, cache: usize) -> Result<Self> {
        Ok(Self {
            db: open_database(path, cache, &[CONFIG])?,
        })
    }

    /// 同一个读事务返回该前缀的键和值。
    pub fn config_scan(&self, prefix: &str) -> Result<Vec<(String, Vec<u8>)>> {
        scan_rows(&self.db, CONFIG, prefix, None, usize::MAX)
    }

    pub fn apply<K, V>(&self, rows: impl IntoIterator<Item = (K, ConfigWrite<V>)>) -> Result<usize>
    where
        K: AsRef<str>,
        V: AsRef<[u8]>,
    {
        let mut rows = rows.into_iter().peekable();
        if rows.peek().is_none() {
            return Ok(0);
        }
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::Immediate)?;
        let mut updated = 0;
        {
            let mut table = txn.open_table(CONFIG)?;
            for (key, write) in rows {
                let key = key.as_ref();
                let saved = table.get(key)?;
                let value = match write {
                    ConfigWrite::IfMissing(_) if saved.is_some() => continue,
                    ConfigWrite::IfMissing(value) | ConfigWrite::Replace(value) => value,
                };
                if saved
                    .as_ref()
                    .is_some_and(|row| row.value() == value.as_ref())
                {
                    continue;
                }
                drop(saved);
                table.insert(key, value.as_ref())?;
                updated += 1;
            }
        }
        if updated > 0 {
            txn.commit()?;
        }
        Ok(updated)
    }

    /// 配置行读取（服务端配置/静态表字节）。
    pub fn config_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(CONFIG)?;
        Ok(table.get(key)?.map(|guard| guard.value().to_vec()))
    }

    /// 只读检查离线配置库；不创建新库或触发恢复。
    pub fn read_config_file(path: &Path, key: &str) -> Result<Option<Vec<u8>>> {
        let db = redb::ReadOnlyDatabase::open(path)?;
        let txn = db.begin_read()?;
        match txn.open_table(CONFIG) {
            Ok(table) => Ok(table.get(key)?.map(|guard| guard.value().to_vec())),
            Err(redb::TableError::TableDoesNotExist(_)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// 原子应用一个资源发布的配置行，并立即 fsync 发布标记 `resources/current`。
    /// 同一发布不再覆盖配置库中的人工定制；新发布仅替换列明的 key，不删除其它行。
    /// 返回实际变更的配置行数（不含发布标记）；任何失败都不会提交部分行或标记。
    pub fn config_apply_release(
        &self,
        id: &str,
        values: &std::collections::BTreeMap<String, Vec<u8>>,
    ) -> Result<usize> {
        anyhow::ensure!(!id.is_empty(), "empty resource release id");
        anyhow::ensure!(
            !values.contains_key("resources/current"),
            "resource configs cannot replace the release marker"
        );
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::Immediate)?;
        let updated = {
            let mut table = txn.open_table(CONFIG)?;
            if table
                .get("resources/current")?
                .is_some_and(|current| current.value() == id.as_bytes())
            {
                return Ok(0);
            }
            let mut updated = 0usize;
            for (key, value) in values {
                let unchanged = table
                    .get(key.as_str())?
                    .is_some_and(|current| current.value() == value.as_slice());
                if !unchanged {
                    table.insert(key.as_str(), value.as_slice())?;
                    updated += 1;
                }
            }
            table.insert("resources/current", id.as_bytes())?;
            updated
        };
        txn.commit()?;
        Ok(updated)
    }

    /// 按前缀枚举配置行 key。
    pub fn config_keys(&self, prefix: &str) -> Result<Vec<String>> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(CONFIG)?;
        let mut out = Vec::new();
        for item in table.range::<&str>(prefix..)? {
            let (key, _) = item?;
            let key = key.value();
            if !key.starts_with(prefix) {
                break;
            }
            out.push(key.to_string());
        }
        Ok(out)
    }
}
