use std::{cell::Cell, path::Path, time::Duration};

use anyhow::{ensure, Context, Result};
use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};

use super::{decode_seq, PlayerSnapshot};

const APP_ID: i64 = 0x4454_4e58;
const SCHEMA_VERSION: i64 = 2;
const FORMAT_VALUE: &[u8] = b"DTNEXT-PLAYER-STORE:2:PARTITIONS:1";

/// Immutable read-only URI deliberately ignores SQLite WAL and never creates shm files.
/// The schema is checkpointed before the v2 sidecar is published and never migrates.
pub(crate) fn validate_schema(path: &Path, check: Option<&dyn Fn(&str) -> Result<()>>) -> Result<()> {
    ensure!(
        crate::format::preflight(path, crate::format::Backend::Sqlite)?,
        "player store is missing"
    );
    let absolute = path.canonicalize()?;
    let raw = absolute
        .to_str()
        .context("SQLite player path is not Unicode")?;
    let raw = raw
        .strip_prefix("\\\\?\\")
        .unwrap_or(raw)
        .replace('\\', "/");
    let mut escaped = String::new();
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/:".contains(&byte) {
            escaped.push(byte as char);
        } else {
            use std::fmt::Write;
            write!(&mut escaped, "%{byte:02X}")?;
        }
    }
    let uri = format!("file:///{}?immutable=1", escaped.trim_start_matches('/'));
    let db = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let app: i64 = db.pragma_query_value(None, "application_id", |row| row.get(0))?;
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    ensure!(
        app == APP_ID && version == SCHEMA_VERSION,
        "unknown SQLite player-store schema"
    );
    db.prepare("SELECT uid,name,value FROM parts LIMIT 0")?;
    db.prepare("SELECT uid,seq FROM player_meta LIMIT 0")?;
    db.prepare("SELECT key,value FROM aux LIMIT 0")?;
    let marker: Vec<u8> = db.query_row(
        "SELECT value FROM shard_meta WHERE key='player_store_format'",
        [],
        |row| row.get(0),
    )?;
    ensure!(marker == FORMAT_VALUE, "unknown SQLite partition schema");
    if let Some(check) = check {
        let mut stmt = db.prepare("SELECT uid FROM player_meta")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            check(row.get_ref(0)?.as_str()?)?;
        }
    }
    Ok(())
}
const UPSERT_AUX: &str = "INSERT INTO aux VALUES (?1, ?2)
    ON CONFLICT(key) DO UPDATE SET value=excluded.value";

pub(super) struct Sqlite {
    conn: Connection,
    full_sync: Cell<bool>,
}

impl Sqlite {
    pub(super) fn open(path: &Path, cache: usize) -> Result<Self> {
        let existing = crate::format::preflight(path, crate::format::Backend::Sqlite)?;
        if existing {
            validate_schema(path, None)?;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(3))?;
        let pragma = |key| conn.pragma_query_value(None, key, |row| row.get::<_, i64>(0));
        let (app, version) = (pragma("application_id")?, pragma("user_version")?);
        let empty = app == 0
            && version == 0
            && conn.query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
                row.get::<_, i64>(0)
            })? == 0;
        ensure!(
            (!existing && empty) || (app == APP_ID && version == SCHEMA_VERSION),
            "unknown SQLite shard schema"
        );
        // Match redb's single-owner guarantee: the application WAL must not have two writers.
        conn.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
        if empty {
            conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        }
        let mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        ensure!(
            mode.eq_ignore_ascii_case("wal"),
            "could not enable SQLite WAL mode"
        );
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(
            None,
            "cache_size",
            -((cache.max(1024 * 1024) / 1024) as i64),
        )?;
        conn.set_prepared_statement_cache_capacity(24);
        let tx = Transaction::new_unchecked(&conn, TransactionBehavior::Immediate)?;
        if empty {
            tx.execute_batch(
                "CREATE TABLE parts (uid TEXT NOT NULL, name TEXT NOT NULL, value BLOB NOT NULL,
                     PRIMARY KEY(uid,name)) WITHOUT ROWID;
                 CREATE TABLE player_meta (uid TEXT PRIMARY KEY, seq BLOB NOT NULL) WITHOUT ROWID;
                 CREATE TABLE shard_meta (key TEXT PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID;
                 CREATE TABLE aux (key TEXT PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID;",
            )?;
            tx.pragma_update(None, "application_id", APP_ID)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.execute(
                "INSERT INTO shard_meta VALUES ('player_store_format',?1)",
                [FORMAT_VALUE],
            )?;
        }
        tx.commit()?;
        if !existing {
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
            crate::format::publish(path, crate::format::Backend::Sqlite)?;
        }
        Ok(Self {
            conn,
            full_sync: Cell::new(true),
        })
    }

    fn write(&self, full: bool) -> Result<Transaction<'_>> {
        // NORMAL amortizes syncs for writes protected by the application WAL.
        // FULL protects auxiliary data and the checkpoint used before application WAL recycling.
        if full != self.full_sync.get() {
            self.conn
                .pragma_update(None, "synchronous", if full { "FULL" } else { "NORMAL" })?;
            self.full_sync.set(full);
        }
        Ok(Transaction::new_unchecked(
            &self.conn,
            TransactionBehavior::Immediate,
        )?)
    }

    pub(super) fn player_ids(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT uid FROM player_meta ORDER BY uid")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(super) fn max_player_seq(&self) -> Result<u64> {
        // seq 是小端 BLOB，不能用 SQL MAX 按字典序比较。
        let mut stmt = self.conn.prepare("SELECT seq FROM player_meta")?;
        let mut rows = stmt.query([])?;
        let mut max = 0;
        while let Some(row) = rows.next()? {
            max = max.max(crate::decode_seq_bytes(row.get_ref(0)?.as_blob()?)?);
        }
        Ok(max)
    }

    pub(super) fn has_player(&self, uid: &str) -> Result<bool> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT seq FROM player_meta WHERE uid=?1")?;
        let seq: Option<Vec<u8>> = stmt.query_row([uid], |row| row.get(0)).optional()?;
        Ok(decode_seq(seq.as_deref())
            .with_context(|| format!("read player sequence for {uid}"))?
            .is_some())
    }

    pub(super) fn load_player(&self, uid: &str) -> Result<Option<PlayerSnapshot>> {
        let tx = self.conn.unchecked_transaction()?;
        let seq: Option<Vec<u8>> = tx
            .query_row("SELECT seq FROM player_meta WHERE uid=?1", [uid], |row| {
                row.get(0)
            })
            .optional()?;
        let Some(seq) = decode_seq(seq.as_deref())
            .with_context(|| format!("read player sequence for {uid}"))?
        else {
            return Ok(None);
        };
        let parts = {
            let mut stmt =
                tx.prepare_cached("SELECT name,value FROM parts WHERE uid=?1 ORDER BY name")?;
            let mut rows = stmt.query([uid])?;
            let mut parts = Vec::new();
            while let Some(row) = rows.next()? {
                let name: String = row.get(0)?;
                let json = crate::codec::decode(&name, row.get_ref(1)?.as_blob()?)
                    .with_context(|| format!("decode player partition {name}"))?;
                parts.push((name, json));
            }
            parts
        };
        tx.commit()?;
        Ok(Some((seq, parts)))
    }

    pub(super) fn save_player(
        &self,
        uid: &str,
        seq: u64,
        parts: &[(&str, Vec<u8>)],
        removed: &[String],
        aux: &[(String, Vec<u8>)],
        full: bool,
    ) -> Result<()> {
        if parts.is_empty() && removed.is_empty() && aux.is_empty() {
            return Ok(());
        }
        let tx = self.write(full)?;
        if !parts.is_empty() || !removed.is_empty() {
            let mut put = tx.prepare_cached(
                "INSERT INTO parts VALUES (?1,?2,?3)
                ON CONFLICT(uid,name) DO UPDATE SET value=excluded.value",
            )?;
            let mut del = tx.prepare_cached("DELETE FROM parts WHERE uid=?1 AND name=?2")?;
            for (name, value) in parts {
                put.execute(params![uid, name, value])?;
            }
            for name in removed {
                del.execute(params![uid, name])?;
            }
            tx.prepare_cached(
                "INSERT INTO player_meta VALUES (?1,?2)
                ON CONFLICT(uid) DO UPDATE SET seq=excluded.seq",
            )?
            .execute(params![uid, seq.to_le_bytes().as_slice()])?;
        }
        Self::apply_aux(&tx, aux, &[])?;
        tx.commit()?;
        Ok(())
    }

    fn get(&self, sql: &str, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .prepare_cached(sql)?
            .query_row([key], |row| row.get(0))
            .optional()?)
    }

    pub(super) fn meta_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        self.get("SELECT value FROM shard_meta WHERE key=?1", key)
    }

    pub(super) fn aux_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        self.get("SELECT value FROM aux WHERE key=?1", key)
    }

    pub(super) fn aux_set_durable(&self, key: &str, value: &[u8]) -> Result<()> {
        let tx = self.write(true)?;
        tx.prepare_cached(UPSERT_AUX)?
            .execute(params![key, value])?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn aux_apply_durable(
        &self,
        upserts: &[(String, Vec<u8>)],
        removals: &[String],
    ) -> Result<()> {
        if upserts.is_empty() && removals.is_empty() {
            return Ok(());
        }
        let tx = self.write(true)?;
        Self::apply_aux(&tx, upserts, removals)?;
        tx.commit()?;
        Ok(())
    }

    fn apply_aux(
        tx: &Transaction<'_>,
        upserts: &[(String, Vec<u8>)],
        removals: &[String],
    ) -> Result<()> {
        if !removals.is_empty() {
            let mut del = tx.prepare_cached("DELETE FROM aux WHERE key=?1")?;
            for key in removals {
                del.execute([key])?;
            }
        }
        if !upserts.is_empty() {
            let mut put = tx.prepare_cached(UPSERT_AUX)?;
            for (key, value) in upserts {
                put.execute(params![key, value])?;
            }
        }
        Ok(())
    }

    pub(super) fn flush_durable(&self, seq: u64) -> Result<()> {
        let tx = self.write(true)?;
        tx.prepare_cached(
            "INSERT INTO shard_meta VALUES ('snapshot_seq',?1)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        )?
        .execute([seq.to_le_bytes().as_slice()])?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn compact(&mut self) -> Result<bool> {
        let pages = |conn: &Connection| {
            conn.pragma_query_value(None, "freelist_count", |row| row.get::<_, i64>(0))
        };
        let before = pages(&self.conn)?;
        if before == 0 {
            return Ok(false);
        }
        self.conn.execute_batch("PRAGMA incremental_vacuum(256)")?;
        Ok(pages(&self.conn)? < before)
    }
}
