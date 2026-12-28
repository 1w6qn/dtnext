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

pub enum TimelineQuery {
    List {
        item_id: Option<String>,
        operation: Option<String>,
        path: Option<Vec<String>>,
        source: Option<String>,
    },
    Event(u64),
    Diff {
        from: u64,
        to: u64,
        path: Option<Vec<String>>,
    },
    At {
        seq: u64,
        path: Vec<String>,
    },
}

pub type TimelineResult = Result<Option<serde_json::Value>, String>;

pub struct PartitionRead {
    pub bytes: Option<Vec<u8>>,
    pub timing: Option<PartitionTiming>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SaveImportMode {
    Preview,
    Create,
    Replace,
    ReplaceGuarded([u8; 32]),
}

impl SaveImportMode {
    pub fn guarded_replace(value: &str) -> Option<Self> {
        if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut digest = [0u8; 32];
        for (index, byte) in digest.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).ok()?;
        }
        Some(Self::ReplaceGuarded(digest))
    }
}

/// The public identity of a read-only official snapshot, never a login session.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialSource {
    pub uid: String,
    pub captured_at: i64,
    pub client_version: String,
    pub res_version: String,
}

impl OfficialSource {
    pub fn valid(&self) -> bool {
        let version = |s: &str, separator| {
            !s.is_empty()
                && s.len() <= 80
                && s.bytes().all(|b| b.is_ascii_digit() || b == separator)
        };
        !self.uid.is_empty()
            && self.uid.len() <= 64
            && self.uid.bytes().all(|b| b.is_ascii_digit())
            && self.captured_at > 0
            && version(&self.client_version, b'.')
            && version(&self.res_version, b'-')
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveImportStats {
    pub nickname: Option<String>,
    pub level: Option<i64>,
    pub operators: usize,
    pub elite2: usize,
    pub cleared_stages: usize,
    pub item_types: usize,
    pub mail_collections: usize,
    pub gold: Option<i64>,
    pub orundum: Option<i64>,
    pub android_diamond: Option<i64>,
    pub ios_diamond: Option<i64>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveImportPreview {
    pub before: Option<SaveImportStats>,
    pub after: SaveImportStats,
    pub added_partitions: Vec<String>,
    pub removed_partitions: Vec<String>,
    pub changed_partitions: Vec<String>,
    pub previous_source: Option<OfficialSource>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveImport {
    pub source_uid: Option<String>,
    pub nickname: Option<String>,
    pub level: Option<i64>,
    pub existed: bool,
    pub origin: Option<OfficialSource>,
    pub guard: Option<String>,
    pub preview: Option<SaveImportPreview>,
}
