//! The player data plane is selectable; the control-plane Store remains redb.
use std::path::Path;

use anyhow::Result;

#[path = "sqlite.rs"]
mod sqlite;

use super::{decode_seq, Store};

pub type PlayerSnapshot = (u64, Vec<(String, Vec<u8>)>);
pub const SQLITE_SHARD_FILE: &str = "state.sqlite3";

pub struct PlayerStore(Backend);

enum Backend {
    Redb(Store),
    Sqlite(sqlite::Sqlite),
}

macro_rules! operations {
    ($(fn $method:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {
        impl PlayerStore {
            $(pub fn $method(&self $(, $arg: $ty)*) -> $ret {
                match &self.0 {
                    Backend::Redb(db) => db.$method($($arg),*),
                    Backend::Sqlite(db) => db.$method($($arg),*),
                }
            })*
        }
    };
}

operations! {
    fn player_ids() -> Result<Vec<String>>;
    fn has_player(uid: &str) -> Result<bool>;
    fn load_player(uid: &str) -> Result<Option<PlayerSnapshot>>;
    fn meta_get(key: &str) -> Result<Option<Vec<u8>>>;
    fn aux_get(key: &str) -> Result<Option<Vec<u8>>>;
    fn aux_set_durable(key: &str, value: &[u8]) -> Result<()>;
    fn aux_apply_durable(upserts: &[(String, Vec<u8>)], removals: &[String]) -> Result<()>;
    fn flush_durable(snapshot_seq: u64) -> Result<()>;
}

impl PlayerStore {
    pub fn redb(path: &Path, cache: usize) -> Result<Self> {
        Ok(Self(Backend::Redb(Store::open(path, cache)?)))
    }

    pub fn sqlite(path: &Path, cache: usize) -> Result<Self> {
        Ok(Self(Backend::Sqlite(sqlite::Sqlite::open(path, cache)?)))
    }

    pub fn compact(&mut self) -> Result<bool> {
        match &mut self.0 {
            Backend::Redb(db) => db.compact(),
            Backend::Sqlite(db) => db.compact(),
        }
    }

    pub fn save_player(
        &self,
        uid: &str,
        seq: u64,
        parts: &[(String, Vec<u8>)],
        removed: &[String],
    ) -> Result<()> {
        match &self.0 {
            Backend::Redb(db) => db.save_player(uid, seq, parts, removed),
            Backend::Sqlite(db) => db.save_player(uid, seq, parts, removed, &[], false),
        }
    }

    pub fn save_player_durable(
        &self,
        uid: &str,
        seq: u64,
        parts: &[(String, Vec<u8>)],
        removed: &[String],
    ) -> Result<()> {
        match &self.0 {
            Backend::Redb(db) => db.save_player_durable(uid, seq, parts, removed),
            Backend::Sqlite(db) => db.save_player(uid, seq, parts, removed, &[], true),
        }
    }

    pub fn save_player_and_aux_durable(
        &self,
        uid: &str,
        seq: u64,
        parts: &[(String, Vec<u8>)],
        removed: &[String],
        aux: &[(String, Vec<u8>)],
    ) -> Result<()> {
        match &self.0 {
            Backend::Redb(db) => db.save_player_and_aux_durable(uid, seq, parts, removed, aux),
            Backend::Sqlite(db) => db.save_player(uid, seq, parts, removed, aux, true),
        }
    }
}
