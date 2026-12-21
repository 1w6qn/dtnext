mod aux_store;
mod config_store;
mod player;
mod codec;
mod format;
mod redb_backend;
mod sqlite;
pub mod wal;

pub use aux_store::AuxStore;
pub use format::{validate_player_store_directory, validate_player_store_owners, validate_player_store_root};
pub use config_store::{ConfigStore, ConfigWrite};
pub use player::{PlayerSnapshot, PlayerStore, SQLITE_SHARD_FILE};
pub use redb_backend::{committed_local_backup, committed_local_player, PLAYER_DB_FILE, PlayerSnapshotReader, SnapshotPartition, read_player_snapshot};

const FORMAT_VALUE: &[u8] = b"DTNEXT-PLAYER-STORE:2:PARTITIONS:1";

/// 缺行表示没有基线，已存在的序号必须是完整的 8 字节小端整数。
pub fn decode_seq(row: Option<&[u8]>) -> anyhow::Result<Option<u64>> {
    row.map(decode_seq_bytes).transpose()
}

fn decode_seq_bytes(bytes: &[u8]) -> anyhow::Result<u64> {
    let raw = bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid sequence length {}, expected 8", bytes.len()))?;
    Ok(u64::from_le_bytes(raw))
}
