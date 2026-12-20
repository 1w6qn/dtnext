use crate::read_timing::PartitionTiming;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShardStat {
    pub id: usize,
    pub players: usize,
    pub store_ok: bool,
    pub wal_bytes: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PlayerListEntry {
    pub uid: String,
    pub shard: usize,
}

#[derive(Default)]
pub struct PlayerList {
    pub entries: Vec<PlayerListEntry>,
    pub total: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PlayerMeta {
    pub uid: String,
    pub shard: usize,
    pub version: u64,
    pub partitions: Vec<String>,
}

pub struct PartitionRead {
    pub bytes: Option<Vec<u8>>,
    pub timing: Option<PartitionTiming>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SaveImportMode {
    Preview,
    Create,
    Replace,
}

pub struct SaveImport {
    pub source_uid: Option<String>,
    pub nickname: Option<String>,
    pub level: Option<i64>,
    pub existed: bool,
}
