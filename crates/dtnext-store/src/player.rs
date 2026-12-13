//! 玩家存储可选 redb 或 SQLite，分区、恢复序号与关联业务行共享事务。
use std::path::Path;

use anyhow::Result;

use super::{redb_backend::RedbPlayer, sqlite::Sqlite};

pub type PlayerSnapshot = (u64, Vec<(String, Vec<u8>)>);
pub const SQLITE_SHARD_FILE: &str = "state.sqlite3";

pub struct PlayerStore(Backend);

enum Backend {
    Redb(RedbPlayer),
    Sqlite(Sqlite),
}

macro_rules! operations {
    ($(fn $method:ident($($arg:ident: $ty:ty),*) -> $ret:ty $(=> $field:ident)?;)*) => {
        impl PlayerStore {
            $(pub fn $method(&self $(, $arg: $ty)*) -> $ret {
                match &self.0 {
                    Backend::Redb(db) => db $(.$field)? .$method($($arg),*),
                    Backend::Sqlite(db) => db.$method($($arg),*),
                }
            })*
        }
    };
}

operations! {
    fn player_ids() -> Result<Vec<String>>;
    fn max_player_seq() -> Result<u64>;
    fn has_player(uid: &str) -> Result<bool>;

    fn meta_get(key: &str) -> Result<Option<Vec<u8>>>;
    fn aux_get(key: &str) -> Result<Option<Vec<u8>>> => aux;
    fn aux_set_durable(key: &str, value: &[u8]) -> Result<()> => aux;
    fn aux_apply_durable(upserts: &[(String, Vec<u8>)], removals: &[String]) -> Result<()> => aux;
    fn flush_durable(snapshot_seq: u64) -> Result<()>;
}

impl PlayerStore {
    pub fn redb(path: &Path, cache: usize) -> Result<Self> {
        if let Some(dir) = path.parent() {
            crate::validate_player_store_directory(dir)?;
        }
        Ok(Self(Backend::Redb(RedbPlayer::open(path, cache)?)))
    }

    pub fn sqlite(path: &Path, cache: usize) -> Result<Self> {
        if let Some(dir) = path.parent() {
            crate::validate_player_store_directory(dir)?;
        }
        Ok(Self(Backend::Sqlite(Sqlite::open(path, cache)?)))
    }

    pub fn load_player(&self, uid: &str) -> Result<Option<PlayerSnapshot>> {
        let snapshot = match &self.0 {
            Backend::Redb(db) => db.load_player(uid)?,
            Backend::Sqlite(db) => db.load_player(uid)?,
        };
        snapshot
            .map(|(seq, parts)| Ok((seq, crate::codec::decode_parts(parts)?)))
            .transpose()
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
        let encoded = crate::codec::encode_parts(parts)?;
        let parts = encoded.as_slice();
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
        let encoded = crate::codec::encode_parts(parts)?;
        let parts = encoded.as_slice();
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
        let encoded = crate::codec::encode_parts(parts)?;
        let parts = encoded.as_slice();
        match &self.0 {
            Backend::Redb(db) => db.save_player_and_aux_durable(uid, seq, parts, removed, aux),
            Backend::Sqlite(db) => db.save_player(uid, seq, parts, removed, aux, true),
        }
    }
}
