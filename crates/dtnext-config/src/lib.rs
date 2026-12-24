pub mod clock;
mod error {
    use std::fmt;

    #[derive(Debug, thiserror::Error)]
    pub enum Error {
        #[error("config: {0}")]
        Config(String),
    }

    impl Error {
        pub fn config(msg: impl fmt::Display) -> Self {
            Error::Config(msg.to_string())
        }
    }

    pub type Result<T> = std::result::Result<T, Error>;
}
pub use error::{Error, Result};

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub listen: String,
    pub arkhub_listen: Option<String>,
    pub arkhub_host: Option<String>,
    pub arkhub_pixel_review_token_env: Option<String>,
    pub arkhub_pixel_public_origin: Option<String>,
    pub autochess_listen: Option<String>,
    pub autochess_host: Option<String>,
    pub autochess_season_path: Option<String>,
    pub autochess_regulation_path: Option<String>,
    pub enemy_duel_listen: Option<String>,
    pub enemy_duel_host: Option<String>,
    pub multiplay_listen: Option<String>,
    pub multiplay_host: Option<String>,
    pub multiplay_policy: MultiplayPolicy,
    pub multiplay_v3_listen: Option<String>,
    pub multiplay_v3_host: Option<String>,
    pub autochess_hidden_boss: Option<serde_json::Value>,
    pub shards: usize,
    pub frozen_time: Option<i64>,
    pub auth_mode: String,
    pub user_accounts: Option<UserAccountsConfig>,
    pub seed_save: Option<String>,
    pub version_test_account_dir: Option<std::path::PathBuf>,
    pub version_test_account_shared: bool,
    pub server_uid: String,
    pub dev_secret: String,
    pub major_version: String,
    pub log_dir: Option<String>,
    pub package: Option<String>,
    pub custom_content_path: Option<std::path::PathBuf>,
    /// Opt in to explicitly supplied local gameplay inputs, separate from original-package mode.
    pub custom_gameplay_inputs: bool,
    pub custom_rune_catalog_path: Option<std::path::PathBuf>,
    pub resource_update: Option<ResourceUpdateConfig>,
    pub asset_distribution: Option<AssetDistributionConfig>,
    pub plugin_delivery: Option<PluginDeliveryConfig>,
    /// 每分片驻留上限。满员时有 log_dir 则落盘逐出最久未访问的玩家，否则拒绝新增玩家。
    pub max_players_per_shard: usize,
    pub max_hot_players_per_shard: usize,
    pub snapshot_interval_ms: u64,
    pub specialization_time_zero: bool,
    pub social_path: Option<String>,
    pub mail_seed_file: Option<String>,
    pub survey_urls: std::collections::BTreeMap<String, String>,
    pub voucher_path: Option<String>,
    pub shop_path: Option<String>,
    pub shop_free_cash_purchase: bool,
    /// 按 UID 或 "*" 配置暂停销售的商品 ID 和寻访池 ID。
    pub purchase_restrictions: std::collections::BTreeMap<String, PurchaseRestrictions>,
    pub crisis_v1_path: Option<String>,
    pub crisis_v2_path: Option<String>,
    pub crisis_v1_season: Option<String>,
    pub crisis_v2_season: Option<String>,
    pub crisis_v2_start_ts: Option<i64>,
    pub rune_archive_day: Option<u8>,
    pub gacha_detail_path: Option<String>,
    /// 外部收款默认关闭；凭据从专用文件和环境变量加载。
    pub external_pay: Option<ExternalPayConfig>,
    /// 基建客户端表情 ID 映射到解锁物品；空列表代表基础表情。
    pub building_emoji_catalog: std::collections::BTreeMap<String, Vec<String>>,
    pub config_path: Option<String>,
    pub storage: StorageConfig,
    pub capture: CaptureConfig,
    pub system_content: SystemContentConfig,
    pub log: LogConfig,
    pub manage: ManageConfig,
    pub client_lua_console: bool,
    /// 同客户端本地导入的动态频道目录；未提供时不开放此离线频道。
    pub communication_channel_dir: Option<std::path::PathBuf>,
}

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

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CaptureConfig {
    pub capacity: usize,
    pub max_body_bytes: usize,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            capacity: 200,
            max_body_bytes: 16 * 1024,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SystemContentConfig {
    pub notice_path: std::path::PathBuf,
    pub marquee_path: std::path::PathBuf,
    pub switch_releases_path: std::path::PathBuf,
}

impl Default for SystemContentConfig {
    fn default() -> Self {
        Self {
            notice_path: "data/system/server-notice.json".into(),
            marquee_path: "data/system/marquee.json".into(),
            switch_releases_path: "data/activity/switch-releases.json".into(),
        }
    }
}

/// Public read-only endpoint for a pre-signed declarative catalog.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginDeliveryConfig {
    #[serde(default)]
    pub catalog: String,
    pub public_key: String,
    pub repository: Option<String>,
}

/// Independent of the server's gameplay package and app authentication.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AssetDistributionConfig {
    pub platform: AssetPlatform,
    pub region: AssetRegion,
    pub mode: AssetMode,
    pub conflict_policy: AssetConflictPolicy,
    pub history_root: String,
    pub current_version: Option<String>,
    pub historical_version: Option<String>,
    pub snapshots: std::collections::BTreeMap<String, AssetSnapshot>,
    pub patches: Vec<AssetPatch>,
    /// Optional pre-signed HTTP bootstrap document. It is served byte-for-byte.
    pub network_config: Option<String>,
}

impl Default for AssetDistributionConfig {
    fn default() -> Self {
        Self {
            platform: AssetPlatform::Windows,
            region: AssetRegion::Cn,
            mode: AssetMode::Current,
            conflict_policy: AssetConflictPolicy::Auto,
            history_root: "data/resource-cache/resource-history".into(),
            current_version: None,
            historical_version: None,
            snapshots: Default::default(),
            patches: Vec::new(),
            network_config: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetPlatform {
    Windows,
    Android,
    Ios,
}

impl AssetPlatform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::Android => "Android",
            Self::Ios => "IOS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetRegion {
    Cn,
    En,
    Jp,
    Kr,
    Tc,
}

impl AssetRegion {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cn => "CN",
            Self::En => "EN",
            Self::Jp => "JP",
            Self::Kr => "KR",
            Self::Tc => "TC",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetMode {
    Current,
    Historical,
    Patch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetConflictPolicy {
    Auto,
    Strict,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetSnapshot {
    pub manifest: Option<String>,
    pub asset_dir: Option<String>,
    pub client_version: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetPatch {
    pub version: String,
    /// 空列表按当前分发清单自动挑选可安全映射的同名差异。
    #[serde(default)]
    pub bundles: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResourceUpdateConfig {
    pub config: String,
    pub root: String,
    pub on_start: bool,
    pub updater: Option<String>,
}

impl Default for ResourceUpdateConfig {
    fn default() -> Self {
        Self {
            config: "config/resources.toml".to_string(),
            root: "data/resources".to_string(),
            on_start: true,
            updater: None,
        }
    }
}

pub use dtnext_log::Config as LogConfig;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ManageConfig {
    pub listen: Option<String>,
    pub readonly: bool,
    pub token_file: Option<String>,
    pub session_ttl_sec: u64,
    pub allowed_origins: String,
    pub enable_console: bool,
    pub lua_console_write: bool,
    pub max_body_bytes: usize,
    pub health_public: bool,
}

impl Default for ManageConfig {
    fn default() -> Self {
        Self {
            listen: None,
            readonly: true,
            token_file: None,
            session_ttl_sec: 3600,
            allowed_origins: String::new(),
            enable_console: true,
            lua_console_write: false,
            max_body_bytes: 65_536,
            health_public: true,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: "127.0.0.1:8443".to_string(),
            arkhub_listen: None,
            arkhub_host: None,
            arkhub_pixel_review_token_env: None,
            arkhub_pixel_public_origin: None,
            autochess_listen: None,
            autochess_host: None,
            autochess_season_path: None,
            autochess_regulation_path: None,
            enemy_duel_listen: None,
            enemy_duel_host: None,
            multiplay_listen: None,
            multiplay_host: None,
            multiplay_policy: MultiplayPolicy::default(),
            multiplay_v3_listen: None,
            multiplay_v3_host: None,
            autochess_hidden_boss: None,
            shards: 0,
            frozen_time: None,
            auth_mode: "single".to_string(),
            user_accounts: None,
            seed_save: None,
            version_test_account_dir: None,
            version_test_account_shared: false,
            server_uid: "1".to_string(),
            dev_secret: "1".to_string(),
            major_version: "446".to_string(),
            log_dir: None,
            package: None,
            custom_content_path: None,
            custom_gameplay_inputs: false,
            custom_rune_catalog_path: None,
            resource_update: None,
            asset_distribution: None,
            plugin_delivery: None,
            max_players_per_shard: 512,
            max_hot_players_per_shard: 0,
            snapshot_interval_ms: 60_000,
            specialization_time_zero: false,
            social_path: None,
            mail_seed_file: None,
            survey_urls: Default::default(),
            voucher_path: None,
            shop_path: None,
            crisis_v1_path: None,
            crisis_v2_path: None,
            crisis_v1_season: None,
            crisis_v2_season: None,
            crisis_v2_start_ts: None,
            rune_archive_day: None,
            gacha_detail_path: None,
            external_pay: None,
            building_emoji_catalog: Default::default(),
            config_path: None,
            storage: StorageConfig::default(),
            capture: CaptureConfig::default(),
            system_content: SystemContentConfig::default(),
            shop_free_cash_purchase: false,
            purchase_restrictions: Default::default(),
            log: LogConfig::default(),
            manage: ManageConfig::default(),
            client_lua_console: false,
            communication_channel_dir: None,
        }
    }
}

impl Config {
    pub fn from_toml(text: &str) -> crate::Result<Self> {
        let config: Self = toml::from_str(text).map_err(|e| crate::Error::config(e.to_string()))?;
        if !(1..=1024).contains(&config.storage.config_cache_mib)
            || config
                .storage
                .shard_cache_mib
                .is_some_and(|v| !(1..=1024).contains(&v))
        {
            return Err(crate::Error::config(
                "[storage] cache sizes must be 1..=1024 MiB",
            ));
        }
        if config.storage.shard_database == ShardDatabase::Sqlite
            && config.log_dir.as_deref().is_none_or(str::is_empty)
        {
            return Err(crate::Error::config(
                "[storage].shard_database = sqlite requires log_dir",
            ));
        }
        if config.storage.require_shard_storage_on_start
            && config.log_dir.as_deref().is_none_or(str::is_empty)
        {
            return Err(crate::Error::config(
                "[storage].require_shard_storage_on_start requires log_dir",
            ));
        }
        if config.capture.capacity > 4096
            || config.capture.max_body_bytes > 256 * 1024
            || config
                .capture
                .capacity
                .saturating_mul(config.capture.max_body_bytes)
                > 64 * 1024 * 1024
        {
            return Err(crate::Error::config("[capture] limits exceeded: 4096 records, 256 KiB/body and 64 MiB retained per direction"));
        }
        if config.system_content.notice_path.as_os_str().is_empty()
            || config.system_content.marquee_path.as_os_str().is_empty()
            || config
                .system_content
                .switch_releases_path
                .as_os_str()
                .is_empty()
        {
            return Err(crate::Error::config(
                "[system_content] paths must not be empty",
            ));
        }
        if !config.custom_gameplay_inputs
            && (config.shop_path.is_some()
                || config.voucher_path.is_some()
                || config.gacha_detail_path.is_some()
                || config.crisis_v1_path.is_some()
                || config.crisis_v2_path.is_some()
                || config.autochess_season_path.is_some()
                || config.autochess_regulation_path.is_some()
                || config.autochess_hidden_boss.is_some()
                || config.custom_rune_catalog_path.is_some()
                || config.rune_archive_day.is_some())
        {
            return Err(crate::Error::config("原包模式不读取外部玩法配置；使用自创玩法请显式设置 custom_gameplay_inputs=true，或删除外部游戏数据路径"));
        }
        if config.rune_archive_day.is_some() && config.custom_rune_catalog_path.is_none() {
            return Err(crate::Error::config(
                "rune_archive_day requires an explicit custom_rune_catalog_path",
            ));
        }
        if config
            .custom_content_path
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(crate::Error::config(
                "custom_content_path must not be empty",
            ));
        }
        Ok(config)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserAccountsConfig {
    pub store_path: String,
    pub pepper_env: String,
    #[serde(default)]
    pub provisioned_only: bool,
    #[serde(default)]
    pub gateway_url: String,
    #[serde(default)]
    pub gateway_token_env: String,
    pub agreement_version: u64,
    #[serde(default = "managed_identity_required")]
    pub require_identity: bool,
}
fn managed_identity_required() -> bool {
    true
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalPayConfig {
    pub notify_base_url: String,
    pub access_token_env: String,
    /// 键为商品位 ID；值为经营者明确核准的 CNY 分。
    pub prices_cents: std::collections::BTreeMap<String, i64>,
    pub wechat: Option<WechatPayConfig>,
    pub alipay: Option<AlipayConfig>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WechatPayConfig {
    pub app_id: String,
    pub mch_id: String,
    pub merchant_serial: String,
    pub private_key_file: String,
    pub platform_key_id: String,
    pub platform_public_key_file: String,
    pub api_v3_key_env: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlipayConfig {
    pub app_id: String,
    pub seller_id: String,
    pub private_key_file: String,
    pub alipay_public_key_file: String,
    #[serde(default)]
    pub sandbox: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PurchaseRestrictions {
    pub shop: std::collections::BTreeSet<String>,
    pub gacha: std::collections::BTreeSet<String>,
}

/// 2021 罗德岛防御协议的服务端运营开关。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MultiplayPolicy {
    pub close: bool,
    pub match_close: bool,
    /// 按账号配置停用组队的截止时间（Unix 秒）。
    pub forbidden_until: std::collections::BTreeMap<String, i64>,
    /// 非空时在该专用目录保存最近的客户端诊断包。
    pub client_log_dir: Option<std::path::PathBuf>,
}

impl MultiplayPolicy {
    pub fn forbidden_for(&self, uid: &str, now: i64) -> i64 {
        self.forbidden_until
            .get(uid)
            .copied()
            .filter(|until| *until > now)
            .unwrap_or(0)
    }
}
