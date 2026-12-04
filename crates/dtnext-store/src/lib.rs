//! 玩家状态存储（M3）：redb 嵌入式数据库。
//!
//! 设计目标（对应 docs/design.md §12 存储层）：
//! - 单文件、无服务进程、纯 Rust（不引入 C 工具链与额外二进制）；
//! - 一个分片一个库（`<log_dir>/shard-<id>/state.redb`），进程内单写者；
//! - 玩家状态按**顶层分区**分行存储：key = `uid\x1f<分区名>`，value = 分区紧凑 JSON 字节；
//!   快照/淘汰只写被改过的分区（dungeon 263KB 而非整玩家 1.3MB）；
//! - 每玩家一行 meta（base_seq）：记录该玩家状态已覆盖到的 WAL 序号，物化时只重放
//!   seq >= base_seq 的尾记录；
//! - `aux` 表承载非玩家状态（订单/社交/邮件等由文件迁移来的数据）；
//! - `meta` 表承载分片级元数据（last snapshot seq 等）。
//!
//! 一致性与旧实现对齐：写入事务用 `Durability::None`（只保证事务原子性，不 fsync），
//! 与 `wal::WalWriter` 的「append 只 flush 不 fsync、kill -9 依赖页缓存」同一语义。

use std::path::Path;

use anyhow::{Context, Result};
use redb::{Database, Durability, ReadableDatabase, ReadableTable, TableDefinition};

mod player;
pub mod wal;
pub use player::{PlayerSnapshot, PlayerStore, SQLITE_SHARD_FILE};

/// 每个分片目录下的数据库文件名。
pub const PLAYER_DB_FILE: &str = "state.redb";

/// 分区行：key = "<uid>\x1f<分区名>"。
const PARTS: TableDefinition<&str, &[u8]> = TableDefinition::new("parts");
/// 玩家元数据行：value = 8 字节 LE base_seq。
const PLAYER_META: TableDefinition<&str, &[u8]> = TableDefinition::new("player_meta");
/// 分片级元数据（"snapshot_seq" 等）。
const SHARD_META: TableDefinition<&str, &[u8]> = TableDefinition::new("shard_meta");
/// 非玩家数据（订单/社交/邮件…）。
const AUX: TableDefinition<&str, &[u8]> = TableDefinition::new("aux");
/// 配置行（服务端配置/静态表；与玩家数据分开，可独立成库）。
const CONFIG: TableDefinition<&str, &[u8]> = TableDefinition::new("config");

const SEP: u8 = 0x1f;

fn part_key(uid: &str, partition: &str) -> String {
    let mut key = String::with_capacity(uid.len() + 1 + partition.len());
    key.push_str(uid);
    key.push(SEP as char);
    key.push_str(partition);
    key
}

fn uid_prefix(uid: &str) -> String {
    let mut key = String::with_capacity(uid.len() + 1);
    key.push_str(uid);
    key.push(SEP as char);
    key
}

fn seq_bytes(seq: u64) -> [u8; 8] {
    seq.to_le_bytes()
}

/// 一个分片的嵌入式状态库。
pub struct Store {
    db: Database,
}

impl Store {
    /// 打开（不存在则创建）一个分片库；`cache_bytes` 是 redb 页缓存上限。
    pub fn open(path: &Path, cache_bytes: usize) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create store dir {}", parent.display()))?;
        }
        let mut builder = redb::Builder::new();
        builder.set_cache_size(cache_bytes.max(1024 * 1024));
        let db = builder
            .create(path)
            .with_context(|| format!("open player database {}", path.display()))?;
        // 建表（redb 首次写事务里 open_table 即创建）。
        let mut txn = db.begin_write()?;
        txn.set_durability(Durability::None)?;
        {
            let _ = txn.open_table(PARTS)?;
            let _ = txn.open_table(PLAYER_META)?;
            let _ = txn.open_table(SHARD_META)?;
            let _ = txn.open_table(AUX)?;
            let _ = txn.open_table(CONFIG)?;
        }
        txn.commit()?;
        Ok(Self { db })
    }

    /// 只读枚举已有玩家的元数据 key，按 uid 字典序返回；不加载玩家分区。
    pub fn player_ids(&self) -> Result<Vec<String>> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(PLAYER_META)?;
        let mut ids = Vec::new();
        for item in table.iter()? {
            let (key, _) = item?;
            ids.push(key.value().to_string());
        }
        Ok(ids)
    }

    /// 只查玩家序号行，不读取所有存档分区。
    pub fn has_player(&self, uid: &str) -> Result<bool> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(PLAYER_META)?;
        let present = table.get(uid)?.is_some_and(|row| decode_seq(row.value()).is_some());
        Ok(present)
    }

    /// 读一个玩家的全部分区行；返回 (base_seq, [(分区名, 分区字节)])。
    /// 该玩家不在库中时返回 None（调用方回退到种子）。
    pub fn load_player(&self, uid: &str) -> Result<Option<(u64, Vec<(String, Vec<u8>)>)>> {
        let txn = self.db.begin_read()?;
        let meta = txn.open_table(PLAYER_META)?;
        let base_seq = match meta.get(uid)? {
            Some(guard) => {
                let bytes = guard.value();
                if bytes.len() < 8 {
                    return Ok(None);
                }
                u64::from_le_bytes(bytes[..8].try_into().expect("8-byte seq"))
            }
            None => return Ok(None),
        };
        drop(meta);
        let parts = txn.open_table(PARTS)?;
        let prefix = uid_prefix(uid);
        let mut out = Vec::new();
        for item in parts.range::<&str>(prefix.as_str()..)? {
            let (key, value) = item?;
            let key = key.value();
            let Some(rest) = key.strip_prefix(prefix.as_str()) else {
                break;
            };
            out.push((rest.to_string(), value.value().to_vec()));
        }
        Ok(Some((base_seq, out)))
    }

    /// 写一个玩家的若干分区行并更新 base_seq（单事务、Durability::None）。
    pub fn save_player(
        &self,
        uid: &str,
        base_seq: u64,
        parts: &[(String, Vec<u8>)],
        removed: &[String],
    ) -> Result<()> {
        self.save_player_with(uid, base_seq, parts, removed, &[], Durability::None)
    }

    /// 同 [`Self::save_player`]，但提交后立即 fsync（淘汰玩家时用，避免 WAL 回收后丢状态）。
    pub fn save_player_durable(
        &self,
        uid: &str,
        base_seq: u64,
        parts: &[(String, Vec<u8>)],
        removed: &[String],
    ) -> Result<()> {
        self.save_player_with(uid, base_seq, parts, removed, &[], Durability::Immediate)
    }

    /// 同一立即落盘事务提交玩家分区与关联 aux 行（如邮件领取标记）。
    /// 不允许调用方把两次独立提交误当作一次原子操作。
    pub fn save_player_and_aux_durable(
        &self,
        uid: &str,
        base_seq: u64,
        parts: &[(String, Vec<u8>)],
        removed: &[String],
        aux: &[(String, Vec<u8>)],
    ) -> Result<()> {
        self.save_player_with(uid, base_seq, parts, removed, aux, Durability::Immediate)
    }

    fn save_player_with(
        &self,
        uid: &str,
        base_seq: u64,
        parts: &[(String, Vec<u8>)],
        removed: &[String],
        aux: &[(String, Vec<u8>)],
        durability: Durability,
    ) -> Result<()> {
        if parts.is_empty() && removed.is_empty() && aux.is_empty() {
            return Ok(());
        }
        let mut txn = self.db.begin_write()?;
        txn.set_durability(durability)?;
        {
            let mut table = txn.open_table(PARTS)?;
            for (name, bytes) in parts {
                table.insert(part_key(uid, name).as_str(), bytes.as_slice())?;
            }
            for name in removed {
                table.remove(part_key(uid, name).as_str())?;
            }
        }
        if !parts.is_empty() || !removed.is_empty() {
            let mut meta = txn.open_table(PLAYER_META)?;
            meta.insert(uid, seq_bytes(base_seq).as_slice())?;
        }
        {
            let mut table = txn.open_table(AUX)?;
            for (key, value) in aux {
                table.insert(key.as_str(), value.as_slice())?;
            }
        }
        txn.commit()?;
        Ok(())
    }

    /// 提交一个事务并强制持久化（Durability::Immediate）。
    ///
    /// redb 的 `Durability::None` 提交只在后续出现 Immediate 提交时才会真正落盘，
    /// 因此快照流程必须在对齐 WAL 之前调用本方法；它会顺带把 `snapshot_seq` 写进
    /// 分片元数据表。
    pub fn flush_durable(&self, snapshot_seq: u64) -> Result<()> {
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::Immediate)?;
        {
            let mut table = txn.open_table(SHARD_META)?;
            table.insert("snapshot_seq", seq_bytes(snapshot_seq).as_slice())?;
        }
        txn.commit()?;
        Ok(())
    }

    /// 尝试压缩库文件（回收空闲页；只会缩小文件，不改数据）。
    pub fn compact(&mut self) -> Result<bool> {
        Ok(self.db.compact()?)
    }

    /// 删除一个玩家的全部行。
    pub fn remove_player(&self, uid: &str) -> Result<()> {
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::None)?;
        {
            let mut parts = txn.open_table(PARTS)?;
            let prefix = uid_prefix(uid);
            let keys: Vec<String> = parts
                .range::<&str>(prefix.as_str()..)?
                .map(|item| item.map(|(key, _)| key.value().to_string()))
                .collect::<std::result::Result<_, _>>()?;
            for key in keys {
                parts.remove(key.as_str())?;
            }
        }
        {
            let mut meta = txn.open_table(PLAYER_META)?;
            meta.remove(uid)?;
        }
        txn.commit()?;
        Ok(())
    }

    /// 分片级元数据读取。
    pub fn meta_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(SHARD_META)?;
        Ok(table.get(key)?.map(|guard| guard.value().to_vec()))
    }

    /// 分片级元数据写入。
    pub fn meta_set(&self, key: &str, value: &[u8]) -> Result<()> {
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::None)?;
        {
            let mut table = txn.open_table(SHARD_META)?;
            table.insert(key, value)?;
        }
        txn.commit()?;
        Ok(())
    }

    /// 非玩家数据读取。
    pub fn aux_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(AUX)?;
        Ok(table.get(key)?.map(|guard| guard.value().to_vec()))
    }

    /// 非玩家数据写入。
    pub fn aux_set(&self, key: &str, value: &[u8]) -> Result<()> {
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::None)?;
        {
            let mut table = txn.open_table(AUX)?;
            table.insert(key, value)?;
        }
        txn.commit()?;
        Ok(())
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

    /// Publish related non-player records and their lookup keys as one durable change.
    pub fn aux_apply_durable(&self, upserts: &[(String, Vec<u8>)], removals: &[String]) -> Result<()> {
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

    /// 非玩家数据删除。
    pub fn aux_remove(&self, key: &str) -> Result<()> {
        self.aux_remove_with(key, Durability::None)
    }

    pub fn aux_remove_durable(&self, key: &str) -> Result<()> {
        self.aux_remove_with(key, Durability::Immediate)
    }

    fn aux_remove_with(&self, key: &str, durability: Durability) -> Result<()> {
        let mut txn = self.db.begin_write()?;
        txn.set_durability(durability)?;
        {
            let mut table = txn.open_table(AUX)?;
            table.remove(key)?;
        }
        txn.commit()?;
        Ok(())
    }

    /// 按前缀枚举非玩家数据（如 "pay:"、"social:"）。
    pub fn aux_scan(&self, prefix: &str) -> Result<Vec<(String, Vec<u8>)>> {
        self.aux_scan_page(prefix, None, usize::MAX)
    }

    pub fn aux_scan_page(&self, prefix: &str, after: Option<&str>, limit: usize) -> Result<Vec<(String, Vec<u8>)>> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(AUX)?;
        let mut out = Vec::new();
        let start = after.filter(|key| key.starts_with(prefix)).unwrap_or(prefix);
        for item in table.range::<&str>(start..)? {
            let (key, value) = item?;
            let key = key.value();
            if !key.starts_with(prefix) || out.len() >= limit {
                break;
            }
            if Some(key) != after {
                out.push((key.to_string(), value.value().to_vec()));
            }
        }
        Ok(out)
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

    /// 配置行写入并立即 fsync（配置文件没有别的副本，必须 durable）。
    pub fn config_set(&self, key: &str, value: &[u8]) -> Result<()> {
        let mut txn = self.db.begin_write()?;
        txn.set_durability(Durability::Immediate)?;
        {
            let mut table = txn.open_table(CONFIG)?;
            table.insert(key, value)?;
        }
        txn.commit()?;
        Ok(())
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

    /// 首次启动导入：目录下所有 .json 文件按 <prefix><文件名> 写入配置行（已存在则跳过）。
    ///
    /// 返回本次新导入的文件数；目录不存在返回 0。导入后库是唯一事实来源，外置文件
    /// 只作为迁移来源保留。
    pub fn config_import_dir(&self, dir: &Path, prefix: &str) -> Result<usize> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(err) => {
                return Err(
                    anyhow::Error::new(err).context(format!("read config dir {}", dir.display()))
                )
            }
        };
        let mut imported = 0usize;
        for entry in entries {
            let entry = entry.context("read config dir entry")?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !name.ends_with(".json") {
                continue;
            }
            let key = format!("{prefix}{name}");
            if self.config_get(&key)?.is_some() {
                continue;
            }
            let bytes = std::fs::read(&path)
                .with_context(|| format!("read config file {}", path.display()))?;
            self.config_set(&key, &bytes)?;
            imported += 1;
        }
        Ok(imported)
    }

    /// 首次启动导入单个文件到指定配置行（已存在则跳过）；返回是否导入。
    pub fn config_import_file(&self, source: &Path, key: &str) -> Result<bool> {
        if self.config_get(key)?.is_some() {
            return Ok(false);
        }
        match std::fs::read(source) {
            Ok(bytes) => {
                self.config_set(key, &bytes)?;
                Ok(true)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => {
                Err(anyhow::Error::new(err)
                    .context(format!("read config file {}", source.display())))
            }
        }
    }
}

/// 从序列化字节读 8 字节 LE 序号（供调用方读 meta 行时复用）。
pub fn decode_seq(bytes: &[u8]) -> Option<u64> {
    let raw: [u8; 8] = bytes.get(..8)?.try_into().ok()?;
    Some(u64::from_le_bytes(raw))
}
