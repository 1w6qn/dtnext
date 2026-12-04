//! 持久化基础设施：玩家分片数据库、独立 redb 业务库和命令日志。

mod player;
mod redb_backend;
mod sqlite;
pub mod wal;

pub use player::{PlayerSnapshot, PlayerStore, SQLITE_SHARD_FILE};
pub use redb_backend::{Store, PLAYER_DB_FILE};

/// 从序列化字节读 8 字节 LE 序号（供调用方读 meta 行时复用）。
pub fn decode_seq(bytes: &[u8]) -> Option<u64> {
    let raw: [u8; 8] = bytes.get(..8)?.try_into().ok()?;
    Some(u64::from_le_bytes(raw))
}
