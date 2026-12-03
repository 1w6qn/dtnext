//! SQLite player-shard backend. The shard's application WAL is independent of SQLite WAL.
use std::{cell::Cell, path::Path, time::Duration};

use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use super::{decode_seq, PlayerSnapshot};

const APP_ID: i64 = 0x4454_4e58;
const UPSERT_AUX: &str = "INSERT INTO aux VALUES (?1, ?2)
    ON CONFLICT(key) DO UPDATE SET value=excluded.value";

pub(super) struct Sqlite {
    conn: Connection,
    full_sync: Cell<bool>,
}

impl Sqlite {
    pub(super) fn open(path: &Path, cache: usize) -> Result<Self> {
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
            empty || (app == APP_ID && version == 1),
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
            tx.pragma_update(None, "user_version", 1)?;
        }
        tx.commit()?;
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

    pub(super) fn has_player(&self, uid: &str) -> Result<bool> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT seq FROM player_meta WHERE uid=?1")?;
        let seq: Option<Vec<u8>> = stmt.query_row([uid], |row| row.get(0)).optional()?;
        seq.as_deref()
            .map(|bytes| decode_seq(bytes).context("invalid SQLite player sequence"))
            .transpose()?;
        Ok(seq.is_some())
    }

    pub(super) fn load_player(&self, uid: &str) -> Result<Option<PlayerSnapshot>> {
        let tx = self.conn.unchecked_transaction()?;
        let seq: Option<Vec<u8>> = tx
            .query_row("SELECT seq FROM player_meta WHERE uid=?1", [uid], |row| {
                row.get(0)
            })
            .optional()?;
        let Some(seq) = seq else { return Ok(None) };
        let seq = decode_seq(&seq).context("invalid SQLite player sequence")?;
        let parts = {
            let mut stmt =
                tx.prepare_cached("SELECT name,value FROM parts WHERE uid=?1 ORDER BY name")?;
            let rows = stmt.query_map([uid], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        tx.commit()?;
        Ok(Some((seq, parts)))
    }

    pub(super) fn save_player(
        &self,
        uid: &str,
        seq: u64,
        parts: &[(String, Vec<u8>)],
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
