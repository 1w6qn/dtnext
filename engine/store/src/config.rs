use std::path::Path;

use anyhow::Result;
use redb::{Database, Durability, ReadableDatabase, ReadableTable, TableDefinition};

use crate::backend::redb::{open_database, RowTable};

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
