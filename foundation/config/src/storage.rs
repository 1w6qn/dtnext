use serde::Deserialize;

/// 玩家分片数据库；独立业务库仍使用 redb。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShardDatabase {
    #[default]
    Redb,
    Sqlite,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageConfig {
    pub shard_database: ShardDatabase,
    pub config_cache_mib: usize,
    pub shard_cache_mib: Option<usize>,
    pub require_shard_storage_on_start: bool,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            shard_database: ShardDatabase::Redb,
            config_cache_mib: 8,
            shard_cache_mib: None,
            require_shard_storage_on_start: false,
        }
    }
}
