mod auxiliary;
mod codec;
mod config;
mod format;
mod player;
mod redb;
mod sqlite;
pub mod wal;

pub use auxiliary::AuxStore;
pub use codec::validate_snapshot_extensions;
pub use config::{ConfigStore, ConfigWrite};
pub use format::{
    validate_player_store_directory, validate_player_store_root, Backend as PlayerBackend,
};
pub use player::{PlayerSnapshot, PlayerStore, SQLITE_SHARD_FILE};
pub use redb::{
    committed_local_backup, committed_local_player, read_player_snapshot, PlayerSnapshotReader,
    SnapshotPartition, PLAYER_DB_FILE,
};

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
