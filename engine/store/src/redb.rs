use std::path::Path;

use anyhow::{Context, Result};
use redb::{Database, DatabaseError, Durability, ReadableDatabase, ReadableTable, TableDefinition};

use super::{
    codec, decode_seq,
    player::{EncodedSnapshot, SnapshotDurability, WriteBatch, WriteTransaction},
    PlayerSnapshot, FORMAT_VALUE,
};

pub const PLAYER_DB_FILE: &str = "state.redb";

/// 分区行：key = "<uid>\x1f<分区名>"。
const PARTS: TableDefinition<&str, &[u8]> = TableDefinition::new("parts");
/// 玩家元数据行：value = 8 字节 LE base_seq。
const PLAYER_META: TableDefinition<&str, &[u8]> = TableDefinition::new("player_meta");
const SHARD_META: TableDefinition<&str, &[u8]> = TableDefinition::new("shard_meta");
/// 非玩家数据（订单/社交/邮件…）。
pub(super) const AUX: TableDefinition<&str, &[u8]> = TableDefinition::new("aux");

const MAX_LOCAL_BYTES: usize = 8 * 1024 * 1024;
const SEP: char = '\x1f';
const FORMAT_KEY: &str = "player_store_format";

pub(crate) fn validate_schema(path: &Path, check: Option<&dyn Fn(&str) -> Result<()>>) -> Result<()> {
    match redb::ReadOnlyDatabase::open(path) {
        Ok(db) => validate_open_schema(&db, check),
        // 非正常退出留下修复标记时，只读打开会失败。写连接完成修复后必须再次核对库内格式。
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
    validate_partition_format(&tx)
}

fn validate_partition_format(tx: &redb::ReadTransaction) -> Result<()> {
    let metadata = tx.open_table(SHARD_META)?;
    anyhow::ensure!(
        metadata.get(FORMAT_KEY)?.as_ref().map(|row| row.value()) == Some(FORMAT_VALUE),
        "unknown redb player-store schema"
    );
    Ok(())
}

fn player_seq(tx: &redb::ReadTransaction, uid: &str) -> Result<Option<u64>> {
    let meta = tx.open_table(PLAYER_META)?;
    decode_seq(meta.get(uid)?.as_ref().map(|row| row.value()))
        .with_context(|| format!("read player sequence for {uid}"))
}

fn part_key(uid: &str, partition: &str) -> String {
    let mut key = String::with_capacity(uid.len() + 1 + partition.len());
    key.push_str(uid);
    key.push(SEP);
    key.push_str(partition);
    key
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
        validate_partition_format(&txn)?;
        Self::from_transaction(&txn, uid)
    }

    fn from_transaction(tx: &redb::ReadTransaction, uid: &'a str) -> Result<Option<Self>> {
        let Some(seq) = player_seq(tx, uid)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            uid,
            seq,
            table: tx.open_table(PARTS)?,
        }))
    }

    fn scan(&self, mut visit: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<()> {
        let prefix = part_key(self.uid, "");
        for row in self.table.range::<&str>(prefix.as_str()..)? {
            let (key, value) = row?;
            let Some(name) = key.value().strip_prefix(prefix.as_str()) else {
                break;
            };
            visit(name, value.value())?;
        }
        Ok(())
    }

    pub fn partition(&self, name: &str) -> Result<SnapshotPartition> {
        let key = part_key(self.uid, name);
        let Some(row) = self.table.get(key.as_str())? else {
            return Ok(SnapshotPartition::Missing);
        };
        if row.value().len() > MAX_LOCAL_BYTES {
            return Ok(SnapshotPartition::TooLarge);
        }
        let json = codec::decode(name, row.value())?;
        Ok(SnapshotPartition::Json(json))
    }
}

pub fn read_player_snapshot(
    path: &Path,
    uid: &str,
    requested: &[&str],
) -> Result<Option<PlayerSnapshot>> {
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
    db: Database,
}

impl RedbPlayer {
    pub(super) fn open(path: &Path, cache: usize) -> Result<Self> {
        let existing = crate::format::Backend::Redb.prepare_open(path)?;
        let db = if existing {
            let mut builder = redb::Builder::new();
            builder.set_cache_size(cache.max(1024 * 1024));
            let db = builder.open(path)?;
            validate_open_schema(&db, None)?;
            db
        } else {
            let db = open_database(path, cache, &[PARTS, PLAYER_META, SHARD_META, AUX])?;
            let mut tx = db.begin_write()?;
            tx.set_durability(Durability::Immediate)?;
            tx.open_table(SHARD_META)?
                .insert(FORMAT_KEY, FORMAT_VALUE)?;
            tx.commit()?;
            crate::format::publish(path, crate::format::Backend::Redb)?;
            db
        };
        Ok(Self { db })
    }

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

    pub fn max_player_seq(&self) -> Result<u64> {
        let txn = self.db.begin_read()?;
        let table = txn.open_table(PLAYER_META)?;
        let mut max = 0;
        for item in table.iter()? {
            let (_, row) = item?;
            max = max.max(crate::decode_seq_bytes(row.value())?);
        }
        Ok(max)
    }

    pub fn has_player(&self, uid: &str) -> Result<bool> {
        let txn = self.db.begin_read()?;
        Ok(player_seq(&txn, uid)?.is_some())
    }

    pub(super) fn partition_keys(&self, uid: &str) -> Result<Vec<String>> {
        let txn = self.db.begin_read()?;
        let mut keys = Vec::new();
        if let Some(reader) = PlayerSnapshotReader::from_transaction(&txn, uid)? {
            reader.scan(|name, _| {
                keys.push(name.to_owned());
                Ok(())
            })?;
        }
        Ok(keys)
    }

    pub(super) fn load_player(&self, uid: &str) -> Result<Option<PlayerSnapshot>> {
        let txn = self.db.begin_read()?;
        let Some(reader) = PlayerSnapshotReader::from_transaction(&txn, uid)? else {
            return Ok(None);
        };
        let mut parts = Vec::new();
        reader.scan(|name, value| {
            parts.push(codec::decode_part(name, value)?);
            Ok(())
        })?;
        Ok(Some((reader.seq, parts)))
    }

    pub(super) fn commit<K: AsRef<str>, V: AsRef<[u8]>>(
        &self,
        batch: WriteBatch<'_, K, V>,
    ) -> Result<()> {
        commit(&self.db, batch)
    }

    pub(super) fn compact(&mut self) -> Result<bool> {
        Ok(self.db.compact()?)
    }

    pub(super) fn meta_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        get(&self.db, SHARD_META, key)
    }

    pub(super) fn aux_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        get(&self.db, AUX, key)
    }
}

pub(super) fn commit<K: AsRef<str>, V: AsRef<[u8]>>(
    db: &Database,
    batch: WriteBatch<'_, K, V>,
) -> Result<()> {
    let mut tx = db.begin_write()?;
    tx.set_durability(match batch.durability() {
        SnapshotDurability::OnCheckpoint => Durability::None,
        SnapshotDurability::Immediate => Durability::Immediate,
    })?;
    batch.apply(&tx)?;
    tx.commit()?;
    Ok(())
}

impl WriteTransaction for redb::WriteTransaction {
    fn snapshot(&self, player: &EncodedSnapshot<'_>) -> Result<()> {
        let mut table = self.open_table(PARTS)?;
        let mut key = part_key(player.uid, "");
        let prefix_len = key.len();
        for (name, bytes) in &player.parts {
            key.truncate(prefix_len);
            key.push_str(name);
            table.insert(key.as_str(), bytes.as_slice())?;
        }
        for name in player.removed {
            key.truncate(prefix_len);
            key.push_str(name);
            table.remove(key.as_str())?;
        }
        self.open_table(PLAYER_META)?
            .insert(player.uid, player.seq.as_slice())?;
        Ok(())
    }

    fn auxiliary<K: AsRef<str>, V: AsRef<[u8]>>(
        &self,
        upserts: &[(K, V)],
        removals: &[K],
    ) -> Result<()> {
        let mut table = self.open_table(AUX)?;
        for key in removals {
            table.remove(key.as_ref())?;
        }
        for (key, value) in upserts {
            table.insert(key.as_ref(), value.as_ref())?;
        }
        Ok(())
    }

    fn checkpoint(&self, seq: &[u8]) -> Result<()> {
        self.open_table(SHARD_META)?.insert("snapshot_seq", seq)?;
        Ok(())
    }
}

pub(super) fn get(db: &Database, table: RowTable, key: &str) -> Result<Option<Vec<u8>>> {
    let txn = db.begin_read()?;
    let table = txn.open_table(table)?;
    Ok(table.get(key)?.map(|guard| guard.value().to_vec()))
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

/// 仅从一次已提交的只读事务导出本机玩家，不触发修复或 WAL 恢复。
pub fn committed_local_player(path: &Path) -> Result<Option<PlayerSnapshot>> {
    let Some(reader) = PlayerSnapshotReader::open(path, "1")? else {
        return Ok(None);
    };
    let mut rows = Vec::new();
    let mut bytes = 0usize;
    reader.scan(|name, value| {
        anyhow::ensure!(
            !name.is_empty()
                && name.len() <= 256
                && rows.len() < 1024
                && value.len() <= MAX_LOCAL_BYTES,
            "快照分区不符合本机备份限制"
        );
        let part = codec::decode_part(name, value)?;
        bytes = bytes.saturating_add(part.1.len());
        anyhow::ensure!(bytes <= MAX_LOCAL_BYTES, "快照超过 8 MiB 本机备份限制");
        rows.push(part);
        Ok(())
    })?;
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
    anyhow::ensure!(row.value().len() <= if id.is_none() { 128 * 1024 } else { MAX_LOCAL_BYTES },
        "备份数据过大，请在原服务核对");
    Ok(Some(row.value().to_vec()))
}
