use serde::Deserialize;

/// 服务端配置。M0 最小集；后续扩展 shard/limits/durability 字段。
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default = "default_listen")]
    pub listen: String,
    #[serde(default)]
    pub admin_listen: Option<String>,
    #[serde(default = "default_shards")]
    pub shards: usize,
    #[serde(default)]
    pub frozen_time: Option<i64>,
    #[serde(default = "default_auth_mode")]
    pub auth_mode: String,
    #[serde(default)]
    pub seed_save: Option<String>,
    #[serde(default = "default_server_uid")]
    pub server_uid: String,
    #[serde(default = "default_dev_secret")]
    pub dev_secret: String,
    #[serde(default = "default_major_version")]
    pub major_version: String,
    #[serde(default)]
    pub log_dir: Option<String>,
    /// 内容包目录（pkg/<content_hash>/）；缺省时 useItem 等模块不可用
    #[serde(default)]
    pub package: Option<String>,
    /// 每分片常驻玩家上限；超出按 LRU 淘汰（淘汰状态先写 cold.log，可恢复）
    #[serde(default = "default_max_players_per_shard")]
    pub max_players_per_shard: usize,
    /// 自动快照间隔（毫秒）；0 = 禁用自动快照（关停时仍会写最终快照）
    #[serde(default = "default_snapshot_interval_ms")]
    pub snapshot_interval_ms: u64,
    #[serde(default)]
    pub log: LogConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LogConfig {
    #[serde(default = "default_log_filter")]
    pub filter: String,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self { filter: default_log_filter() }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: default_listen(),
            admin_listen: None,
            shards: default_shards(),
            frozen_time: None,
            auth_mode: default_auth_mode(),
            seed_save: None,
            server_uid: default_server_uid(),
            dev_secret: default_dev_secret(),
            major_version: default_major_version(),
            log_dir: None,
            package: None,
            max_players_per_shard: default_max_players_per_shard(),
            snapshot_interval_ms: default_snapshot_interval_ms(),
            log: LogConfig::default(),
        }
    }
}

impl Config {
    /// 从 TOML 文本解析，缺省字段用默认值。
    pub fn from_toml(text: &str) -> crate::Result<Self> {
        toml::from_str(text).map_err(|e| crate::Error::config(e.to_string()))
    }
}

fn default_listen() -> String {
    "127.0.0.1:8443".to_string()
}
fn default_shards() -> usize {
    0
}
fn default_auth_mode() -> String {
    "single".to_string()
}
fn default_server_uid() -> String {
    "1".to_string()
}
fn default_dev_secret() -> String {
    "1".to_string()
}
fn default_major_version() -> String {
    "446".to_string()
}
fn default_max_players_per_shard() -> usize {
    512
}
fn default_snapshot_interval_ms() -> u64 {
    60_000
}
fn default_log_filter() -> String {
    "info".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_stable() {
        let cfg = Config::from_toml("").unwrap();
        assert_eq!(cfg.listen, "127.0.0.1:8443");
        assert_eq!(cfg.shards, 0);
        assert_eq!(cfg.auth_mode, "single");
        assert_eq!(cfg.max_players_per_shard, 512);
        assert_eq!(cfg.snapshot_interval_ms, 60_000);
        assert_eq!(cfg.log.filter, "info");
        assert!(cfg.frozen_time.is_none());
    }

    #[test]
    fn parses_full_config() {
        let text = "listen = \"0.0.0.0:9000\"\nshards = 4\nfrozen_time = 1700000000\nauth_mode = \"real\"\n[log]\nfilter = \"debug\"\n";
        let cfg = Config::from_toml(text).unwrap();
        assert_eq!(cfg.listen, "0.0.0.0:9000");
        assert_eq!(cfg.shards, 4);
        assert_eq!(cfg.frozen_time, Some(1_700_000_000));
        assert_eq!(cfg.auth_mode, "real");
        assert_eq!(cfg.log.filter, "debug");
    }
}