use std::path::Path;

use anyhow::Result;

use super::backend::{redb::RedbPlayer, sqlite::Sqlite};
use super::codec;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SnapshotDurability {
    OnCheckpoint,
    Immediate,
}

pub type PlayerSnapshot = (u64, Vec<(String, Vec<u8>)>);
pub const SQLITE_SHARD_FILE: &str = "state.sqlite3";

pub struct PlayerStore(Backend);

enum Backend {
    Redb(RedbPlayer),
    Sqlite(Sqlite),
}

pub(super) struct EncodedSnapshot<'a> {
    pub uid: &'a str,
    pub seq: [u8; 8],
    pub parts: Vec<(&'a str, Vec<u8>)>,
    pub removed: &'a [String],
}

impl<'a> EncodedSnapshot<'a> {
    fn prepare(
        uid: &'a str,
        seq: u64,
        parts: &'a [(String, Vec<u8>)],
        removed: &'a [String],
    ) -> Result<Option<Self>> {
        if parts.is_empty() && removed.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self {
            uid,
            seq: seq.to_le_bytes(),
            parts: codec::encode_parts(parts)?,
            removed,
        }))
    }
}

pub(super) trait WriteTransaction {
    fn snapshot(&self, player: &EncodedSnapshot<'_>) -> Result<()>;
    fn auxiliary<K: AsRef<str>, V: AsRef<[u8]>>(
        &self,
        upserts: &[(K, V)],
        removals: &[K],
    ) -> Result<()>;
    fn checkpoint(&self, seq: &[u8]) -> Result<()>;
}

pub(super) enum WriteBatch<'a, K = String, V = Vec<u8>> {
    Deferred(EncodedSnapshot<'a>),
    Durable {
        snapshot: Option<EncodedSnapshot<'a>>,
        upserts: &'a [(K, V)],
        removals: &'a [K],
    },
    Checkpoint([u8; 8]),
}

impl<K: AsRef<str>, V: AsRef<[u8]>> WriteBatch<'_, K, V> {
    pub(super) fn durability(&self) -> SnapshotDurability {
        match self {
            Self::Deferred(_) => SnapshotDurability::OnCheckpoint,
            Self::Durable { .. } | Self::Checkpoint(_) => SnapshotDurability::Immediate,
        }
    }

    pub(super) fn apply(self, tx: &impl WriteTransaction) -> Result<()> {
        match self {
            Self::Deferred(snapshot) => tx.snapshot(&snapshot),
            Self::Durable {
                snapshot,
                upserts,
                removals,
            } => {
                if let Some(player) = snapshot {
                    tx.snapshot(&player)?;
                }
                if !upserts.is_empty() || !removals.is_empty() {
                    tx.auxiliary(upserts, removals)?;
                }
                Ok(())
            }
            Self::Checkpoint(seq) => tx.checkpoint(&seq),
        }
    }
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
    fn partition_keys(uid: &str) -> Result<Vec<String>>;
    fn load_player(uid: &str) -> Result<Option<PlayerSnapshot>>;
    fn max_player_seq() -> Result<u64>;
    fn has_player(uid: &str) -> Result<bool>;

    fn meta_get(key: &str) -> Result<Option<Vec<u8>>>;
    fn aux_get(key: &str) -> Result<Option<Vec<u8>>>;
}

impl PlayerStore {
    pub fn redb(path: &Path, cache: usize) -> Result<Self> {
        Ok(Self(Backend::Redb(RedbPlayer::open(path, cache)?)))
    }

    pub fn sqlite(path: &Path, cache: usize) -> Result<Self> {
        Ok(Self(Backend::Sqlite(Sqlite::open(path, cache)?)))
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
        let Some(snapshot) = EncodedSnapshot::prepare(uid, seq, parts, removed)? else {
            return Ok(());
        };
        let batch: WriteBatch = WriteBatch::Deferred(snapshot);
        self.commit(batch)
    }

    /// 玩家分区和关联记录必须在同一事务中落盘，避免重复领取邮件等奖励。
    pub fn save_player_and_aux_durable(
        &self,
        uid: &str,
        seq: u64,
        parts: &[(String, Vec<u8>)],
        removed: &[String],
        aux: &[(String, Vec<u8>)],
    ) -> Result<()> {
        let snapshot = EncodedSnapshot::prepare(uid, seq, parts, removed)?;
        self.write_durable(snapshot, aux, &[])
    }

    pub fn aux_set_durable(&self, key: &str, value: &[u8]) -> Result<()> {
        self.aux_apply_borrowed(&[(key, value)], &[])
    }

    pub fn aux_apply_durable(
        &self,
        upserts: &[(String, Vec<u8>)],
        removals: &[String],
    ) -> Result<()> {
        self.write_durable(None, upserts, removals)
    }

    pub fn aux_apply_borrowed(
        &self,
        upserts: &[(&str, &[u8])],
        removals: &[&str],
    ) -> Result<()> {
        self.write_durable(None, upserts, removals)
    }

    fn write_durable<K: AsRef<str>, V: AsRef<[u8]>>(
        &self,
        snapshot: Option<EncodedSnapshot<'_>>,
        upserts: &[(K, V)],
        removals: &[K],
    ) -> Result<()> {
        if snapshot.is_none() && upserts.is_empty() && removals.is_empty() {
            return Ok(());
        }
        self.commit(WriteBatch::Durable {
            snapshot,
            upserts,
            removals,
        })
    }

    /// 水位提交必须连同之前受 WAL 保护的分区一起持久化，之后才可回收日志。
    pub fn flush_durable(&self, snapshot_seq: u64) -> Result<()> {
        let checkpoint: WriteBatch = WriteBatch::Checkpoint(snapshot_seq.to_le_bytes());
        self.commit(checkpoint)
    }

    fn commit<K: AsRef<str>, V: AsRef<[u8]>>(&self, batch: WriteBatch<'_, K, V>) -> Result<()> {
        match &self.0 {
            Backend::Redb(db) => db.commit(batch),
            Backend::Sqlite(db) => db.commit(batch),
        }
    }
}
