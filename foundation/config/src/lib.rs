mod accounts;
mod assets;
pub mod clock;
mod error;
mod management;
mod multiplayer;
mod payments;
mod storage;

pub use accounts::UserAccountsConfig;
pub use assets::{
    AssetConflictPolicy, AssetDistributionConfig, AssetMode, AssetPatch, AssetPlatform, AssetRegion,
    AssetSnapshot, PluginDeliveryConfig, ResourceUpdateConfig, SystemContentConfig,
};
pub use dtnext_log::Config as LogConfig;
pub use error::{Error, Result};
pub use management::{CaptureConfig, ManageConfig};
pub use multiplayer::MultiplayPolicy;
pub use payments::{AlipayConfig, ExternalPayConfig, PurchaseRestrictions, WechatPayConfig};
pub use storage::{ShardDatabase, StorageConfig};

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
