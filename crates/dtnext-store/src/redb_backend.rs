//! redb 实现：玩家分片与采用 redb 的独立业务库。

use std::path::Path;

use anyhow::{Context, Result};
use redb::{Database, DatabaseError, Durability, ReadableDatabase, ReadableTable, TableDefinition};

use crate::aux_store::AuxStore;

use super::decode_seq;

/// 每个分片目录下的数据库文件名。
pub const PLAYER_DB_FILE: &str = "state.redb";

/// 分区行：key = "<uid>\x1f<分区名>"。
const PARTS: TableDefinition<&str, &[u8]> = TableDefinition::new("parts");
/// 玩家元数据行：value = 8 字节 LE base_seq。
const PLAYER_META: TableDefinition<&str, &[u8]> = TableDefinition::new("player_meta");
/// 分片级元数据（"snapshot_seq" 等）。
const SHARD_META: TableDefinition<&str, &[u8]> = TableDefinition::new("shard_meta");
/// 非玩家数据（订单/社交/邮件…）。
pub(super) const AUX: TableDefinition<&str, &[u8]> = TableDefinition::new("aux");

const SEP: u8 = 0x1f;
const FORMAT_KEY: &str = "player_store_format";
const FORMAT_VALUE: &[u8] = b"DTNEXT-PLAYER-STORE:2:PARTITIONS:1";

pub(crate) fn validate_schema(path: &Path, check: Option<&dyn Fn(&str) -> Result<()>>) -> Result<()> {
    anyhow::ensure!(
        crate::format::preflight(path, crate::format::Backend::Redb)?,
        "player store missing"
    );
    match redb::ReadOnlyDatabase::open(path) {
        Ok(db) => validate_open_schema(&db, check),
        // A forcibly stopped writer leaves redb's repair bit set. The verified
        // application sidecar gates this case; the service writer checks the
        // embedded schema again after redb repairs itself and before app writes.
        Err(DatabaseError::RepairAborted) => Ok(()),
        Err(error) => Err(error).context("validate current redb player store read-only"),
    }
}

fn validate_open_schema(db: &impl ReadableDatabase, check: Option<&dyn Fn(&str) -> Result<()>>) -> Result<()> {
    let tx = db.begin_read()?;
    tx.open_table(PARTS)?;
    let players = tx.open_table(PLAYER_META)?;
    if let Some(check) = check {
        for row in players.iter()? {
            check(row?.0.value())?;
        }
    }
    tx.open_table(AUX)?;
    let meta = tx.open_table(SHARD_META)?;
    anyhow::ensure!(
        meta.get(FORMAT_KEY)?.as_ref().map(|row| row.value()) == Some(FORMAT_VALUE),
        "unknown redb player-store schema"
    );
    Ok(())
}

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

pub(super) type RowTable = TableDefinition<'static, &'static str, &'static [u8]>;

pub(super) fn open_database(
    path: &Path,
    cache_bytes: usize,
    tables: &[RowTable],
) -> Result<Database> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create store dir {}", parent.display()))?;
    }
    let mut builder = redb::Builder::new();
    builder.set_cache_size(cache_bytes.max(1024 * 1024));
    let db = builder
        .create(path)
        .with_context(|| format!("open database {}", path.display()))?;
    let mut txn = db.begin_write()?;
    txn.set_durability(Durability::None)?;
    for definition in tables {
        txn.open_table(*definition)?;
    }
    txn.commit()?;
    Ok(db)
}

/// 只读表持有本次读事务，可逐个投影可选分区，不跨快照拼接，也不打开 WAL。
pub struct PlayerSnapshotReader<'a> {
    uid: &'a str,
    pub seq: u64,
    table: redb::ReadOnlyTable<&'static str, &'static [u8]>,
}

pub enum SnapshotPartition {
    Missing,
    TooLarge,
    Json(Vec<u8>),
}

impl<'a> PlayerSnapshotReader<'a> {
    pub fn open(path: &Path, uid: &'a str) -> Result<Option<Self>> {
        anyhow::ensure!(
            crate::format::preflight(path, crate::format::Backend::Redb)?,
            "player store missing"
        );
        let db = redb::ReadOnlyDatabase::open(path)
            .context("无法只读打开存档快照；若有服务占用，请先正常停服")?;
        let txn = db.begin_read()?;
        let schema = txn.open_table(SHARD_META)?;
        anyhow::ensure!(
            schema.get(FORMAT_KEY)?.as_ref().map(|row| row.value()) == Some(FORMAT_VALUE),
            "unknown redb player-store schema"
        );
        let meta = txn.open_table(PLAYER_META)?;
        let Some(seq) = decode_seq(meta.get(uid)?.as_ref().map(|value| value.value()))? else {
            return Ok(None);
        };
        Ok(Some(Self { uid, seq, table: txn.open_table(PARTS)? }))
    }

    pub fn partition(&self, name: &str) -> Result<SnapshotPartition> {
        let key = part_key(self.uid, name);
        let Some(row) = self.table.get(key.as_str())? else {
            return Ok(SnapshotPartition::Missing);
        };
        if row.value().len() > 8 * 1024 * 1024 {
            return Ok(SnapshotPartition::TooLarge);
        }
        let json = crate::codec::decode(name, row.value())
            .with_context(|| format!("decode player partition {name}"))?;
        Ok(SnapshotPartition::Json(json))
    }
}

pub fn read_player_snapshot(
    path: &Path,
    uid: &str,
    requested: &[&str],
) -> Result<Option<crate::PlayerSnapshot>> {
    let Some(reader) = PlayerSnapshotReader::open(path, uid)? else {
        return Ok(None);
    };
    let mut rows = Vec::new();
    for &name in requested {
        match reader.partition(name)? {
            SnapshotPartition::Missing => {}
            SnapshotPartition::TooLarge => anyhow::bail!("存档分区超过读取限制"),
            SnapshotPartition::Json(bytes) => rows.push((name.to_owned(), bytes)),
        }
    }
    Ok(Some((reader.seq, rows)))
}

pub(super) struct RedbPlayer {
    pub(super) aux: AuxStore,
}

impl RedbPlayer {
    pub(super) fn open(path: &Path, cache: usize) -> Result<Self> {
        let existing = crate::format::preflight(path, crate::format::Backend::Redb)?;
        if existing {
            validate_schema(path, None)?;
        }
        let db = if existing {
            let mut builder = redb::Builder::new();
            builder.set_cache_size(cache.max(1024 * 1024));
            let db = builder.open(path)?;
            validate_open_schema(&db, None)?;
            db
        } else {
            open_database(path, cache, &[PARTS, PLAYER_META, SHARD_META, AUX])?
        };
        if !existing {
            let mut tx = db.begin_write()?;
            tx.set_durability(Durability::Immediate)?;
            tx.open_table(SHARD_META)?
                .insert(FORMAT_KEY, FORMAT_VALUE)?;
            tx.commit()?;
            crate::format::publish(path, crate::format::Backend::Redb)?;
        }
        Ok(Self {
            aux: AuxStore { db },
        })
    }

    /// 只读枚举已有玩家的元数据 key，按 uid 字典序返回；不加载玩家分区。
    pub fn player_ids(&self) -> Result<Vec<String>> {
        let txn = self.aux.db.begin_read()?;
        let table = txn.open_table(PLAYER_META)?;
        let mut ids = Vec::new();
        for item in table.iter()? {
            let (key, _) = item?;
            ids.push(key.value().to_string());
        }
        Ok(ids)
    }

    pub fn max_player_seq(&self) -> Result<u64> {
        let txn = self.aux.db.begin_read()?;
        let table = txn.open_table(PLAYER_META)?;
        let mut max = 0;
        for item in table.iter()? {
            let (_, row) = item?;
            max = max.max(crate::decode_seq_bytes(row.value())?);
        }
        Ok(max)
    }

    /// 只查玩家序号行，不读取所有存档分区。
    pub fn has_player(&self, uid: &str) -> Result<bool> {
        let txn = self.aux.db.begin_read()?;
        let table = txn.open_table(PLAYER_META)?;
        let row = table.get(uid)?;
        Ok(decode_seq(row.as_ref().map(|row| row.value()))
            .with_context(|| format!("read player sequence for {uid}"))?
            .is_some())
    }

    /// 读一个玩家的全部分区行；返回 (base_seq, [(分区名, 分区字节)])。
    /// 该玩家不在库中时返回 None（调用方回退到种子）。
    pub fn load_player(&self, uid: &str) -> Result<Option<(u64, Vec<(String, Vec<u8>)>)>> {
        let txn = self.aux.db.begin_read()?;
        let schema = txn.open_table(SHARD_META)?;
        anyhow::ensure!(
            schema.get(FORMAT_KEY)?.as_ref().map(|row| row.value()) == Some(FORMAT_VALUE),
            "unknown redb player-store schema"
        );
        let meta = txn.open_table(PLAYER_META)?;
        let Some(base_seq) = decode_seq(meta.get(uid)?.as_ref().map(|row| row.value()))
            .with_context(|| format!("read player sequence for {uid}"))?
        else {
            return Ok(None);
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
        let mut txn = self.aux.db.begin_write()?;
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
        let mut txn = self.aux.db.begin_write()?;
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
        Ok(self.aux.db.compact()?)
    }

    /// 分片级元数据读取。
    pub fn meta_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let txn = self.aux.db.begin_read()?;
        let table = txn.open_table(SHARD_META)?;
        Ok(table.get(key)?.map(|guard| guard.value().to_vec()))
    }
}

pub(super) fn scan_rows(
    db: &Database,
    definition: RowTable,
    prefix: &str,
    after: Option<&str>,
    limit: usize,
) -> Result<Vec<(String, Vec<u8>)>> {
    let txn = db.begin_read()?;
    let table = txn.open_table(definition)?;
    let mut out = Vec::new();
    let start = after
        .filter(|key| key.starts_with(prefix))
        .unwrap_or(prefix);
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

/// Independent of the service writer. Reads a single previously committed Redb
/// transaction; WAL replay, repairs and unrelated player/AUX data are excluded.
pub fn committed_local_player(path: &Path) -> Result<Option<crate::PlayerSnapshot>> {
    let Some(reader) = PlayerSnapshotReader::open(path, "1")? else {
        return Ok(None);
    };
    let prefix = uid_prefix("1");
    let mut rows = Vec::new();
    let mut bytes = 0usize;
    for row in reader.table.range::<&str>(prefix.as_str()..)? {
        let (key, value) = row?;
        let Some(name) = key.value().strip_prefix(prefix.as_str()) else { break; };
        anyhow::ensure!(!name.is_empty() && name.len() <= 256 && rows.len() < 1024
            && value.value().len() <= 8 * 1024 * 1024, "快照分区不符合本机备份限制");
        let decoded = crate::codec::decode(name, value.value())?;
        bytes = bytes.saturating_add(decoded.len());
        anyhow::ensure!(bytes <= 8 * 1024 * 1024, "快照超过 8 MiB 本机备份限制");
        rows.push((name.to_owned(), decoded));
    }
    Ok(Some((reader.seq, rows)))
}

/// Only the single-player desktop backup index and the selected backup body.
/// The caller must validate the index checksum before using any snapshot.
pub fn committed_local_backup(path: &Path, id: Option<&str>) -> Result<Option<Vec<u8>>> {
    anyhow::ensure!(
        crate::format::preflight(path, crate::format::Backend::Redb)?,
        "player store missing"
    );
    let key = if let Some(id) = id {
        anyhow::ensure!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()), "备份编号无效");
        format!("ops-backup:{id}:1")
    } else {
        "ops-backup-index:1".to_owned()
    };
    let db = redb::ReadOnlyDatabase::open(path)?;
    validate_open_schema(&db, None)?;
    let tx = db.begin_read()?;
    let aux = tx.open_table(AUX)?;
    let Some(row) = aux.get(key.as_str())? else { return Ok(None); };
    anyhow::ensure!(row.value().len() <= if id.is_none() { 128 * 1024 } else { 8 * 1024 * 1024 },
        "备份数据过大，请在原服务核对");
    Ok(Some(row.value().to_vec()))
}
