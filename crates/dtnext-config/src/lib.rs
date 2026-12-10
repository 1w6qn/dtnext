//! Process configuration and validation, independent of network and storage implementations.

mod error;
pub use error::{Error, Result};

use serde::Deserialize;

/// 服务端配置；由 Default 单独定义缺省值。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub listen: String,
    /// ArkHub TCP 监听地址。未指定时使用游戏 HTTP 监听 IP 和端口 30000 起的可用端口。
    pub arkhub_listen: Option<String>,
    /// 客户端可达的 ArkHub 主机名。未指定时取游戏 HTTP 请求的 Host。
    pub arkhub_host: Option<String>,
    /// 画像审核服务的独立 Bearer 凭据，通过环境变量注入；缺省不开放审核入口。
    pub arkhub_pixel_review_token_env: Option<String>,
    /// 反代后的画像下载源站；不设置时回落到当前 HTTP 请求。
    pub arkhub_pixel_public_origin: Option<String>,
    pub autochess_listen: Option<String>,
    pub autochess_host: Option<String>,
    /// 历史卫戍协议使用的同版本 activity_table JSON。
    pub autochess_season_path: Option<String>,
    pub autochess_regulation_path: Option<String>,
    /// 争锋频道 TCP 监听地址。默认使用游戏 HTTP 监听 IP 和 8543 端口。
    pub enemy_duel_listen: Option<String>,
    /// 争锋频道 TCP 服务对外主机名。默认使用游戏 HTTP 请求的 Host。
    pub enemy_duel_host: Option<String>,
    /// 罗德岛防御协议 TCP 监听地址。默认沿用 HTTP 监听 IP，使用一个可用端口。
    pub multiplay_listen: Option<String>,
    /// 客户端可达的主机名。缺省取游戏 HTTP 请求的 Host。
    pub multiplay_host: Option<String>,
    pub multiplay_policy: MultiplayPolicy,
    /// Optional standalone V1 authority. V3 and other modes remain local.
    pub multiplay_authority: Option<MultiplayAuthorityConfig>,
    /// TCP 网关监听地址。缺省沿用 HTTP 的监听 IP 并优先使用 8544。
    pub multiplay_v3_listen: Option<String>,
    /// 返回给客户端的网关主机名。缺省取当前 HTTP 请求的 Host。
    pub multiplay_v3_host: Option<String>,
    pub autochess_hidden_boss: Option<serde_json::Value>,
    /// 旧启动配置兼容字段；新配置请使用 [manage].listen。
    pub admin_listen: Option<String>,
    pub shards: usize,
    pub frozen_time: Option<i64>,
    pub auth_mode: String,
    pub user_accounts: Option<UserAccountsConfig>,
    pub seed_save: Option<String>,
    /// 仅本机：按已验证资源发布 ID 隔离并首次创建满养测试账号。
    pub version_test_account_dir: Option<std::path::PathBuf>,
    /// Opt in to a persistent maxed save shared by resource releases.
    pub version_test_account_shared: bool,
    pub server_uid: String,
    pub dev_secret: String,
    pub major_version: String,
    pub log_dir: Option<String>,
    /// 内容包目录（pkg/<content_hash>/）；缺省时 useItem 等模块不可用
    pub package: Option<String>,
    /// 可选的服务端自定义内容 JSON，相对进程工作目录。
    pub custom_content_path: Option<std::path::PathBuf>,
    /// 可选国服逐局掉落模式快照，缺省时使用旧估算。
    pub stage_drop_patterns_path: Option<String>,
    /// 集成战略地图配置（JSON）；相对进程工作目录，缺省用内置地图。
    pub rlv2_map_path: Option<String>,
    /// 集成战略候选池权重配置（JSON）；相对进程工作目录，缺省所有候选等权。
    pub rlv2_pool_path: Option<String>,
    /// 可选资源发布更新；不配置时维持原内容包与配置库启动行为。
    pub resource_update: Option<ResourceUpdateConfig>,
    /// Optional official resource distribution and a persisted version-selection profile.
    pub asset_distribution: Option<AssetDistributionConfig>,
    /// Signed declarative client plug-in catalogue; disabled by default.
    pub plugin_delivery: Option<PluginDeliveryConfig>,
    /// 每分片驻留玩家上限，超出时淘汰最久未访问的玩家。
    pub max_players_per_shard: usize,
    /// 每分片保留解析槽树与同步响应缓存的玩家数，0 表示不限制。
    pub max_hot_players_per_shard: usize,
    /// 自动快照间隔（毫秒）；0 = 禁用自动快照（关停时仍会写最终快照）
    pub snapshot_interval_ms: u64,
    /// 训练室专精是否即时完成（false = 官方按时长训练；true 仅用于本地验证）
    pub specialization_time_zero: bool,
    /// 社交关系（好友/申请/星标）状态库路径（redb）；缺省 `data/social.redb`
    pub social_path: Option<String>,
    /// 旧邮件库文件路径（`data/mails.json`）：启动时一次性导入分片状态库 aux，之后不再读写
    pub mail_path: Option<String>,
    /// 邮件种子模板文件（JSON：{\"mails\":[MailTemplate,...]} 或裸数组）；缺省不发种子邮件
    pub mail_seed_file: Option<String>,
    /// 本地运营配置的问卷 ID 到 HTTPS 链接；缺省不开放问卷。
    pub survey_urls: std::collections::BTreeMap<String, String>,
    /// 仓库凭证表（干员兑换券池）；缺省 `data/depot/voucher.json`，文件缺失时干员凭证不可用
    pub voucher_path: Option<String>,
    /// 商店静态售卖表目录（`data/shop/*.json`）；缺省 `data/shop`，目录缺失时列表退化空
    pub shop_path: Option<String>,
    /// 是否允许无支付凭证的现金商品/组合包直接发货（默认 false；仅本地验证用）
    pub shop_free_cash_purchase: bool,
    /// 按 UID 或 "*" 配置暂停销售的商品 ID 和寻访池 ID。
    pub purchase_restrictions: std::collections::BTreeMap<String, PurchaseRestrictions>,
    /// 危机合约 V1 静态地图目录（`data/crisis/*.json`）；缺省 `data/crisis`
    pub crisis_v1_path: Option<String>,
    /// 危机合约 V2 静态地图目录（`data/crisisV2/*.json`）；缺省 `data/crisisV2`
    pub crisis_v2_path: Option<String>,
    /// 危机合约 V1 赛季文件名（缺省 cc1）
    pub crisis_v1_season: Option<String>,
    /// 危机合约 V2 赛季文件名（缺省 cc1）
    pub crisis_v2_season: Option<String>,
    /// 危机合约 V2 归档赛季重开的 Unix 秒；缺省沿用原始赛期。
    pub crisis_v2_start_ts: Option<i64>,
    /// 初代危机合约归档日。第 1～14 日作战与商店开放，第 15～21 日仅开放商店。
    pub rune_archive_day: Option<u8>,
    /// 寻访卡池详情表（`data/gacha/gacha_detail_table.json`）；缺省同路径
    pub gacha_detail_path: Option<String>,
    /// 支付订单持久化文件（`data/pay/orders.json`）；缺省同路径。首次启动一次性导入分片状态库。
    pub pay_orders_path: Option<String>,
    /// 外部收款默认关闭；凭据从专用文件和环境变量加载。
    pub external_pay: Option<ExternalPayConfig>,
    /// 基建客户端表情 ID 映射到解锁物品；空列表代表基础表情。
    pub building_emoji_catalog: std::collections::BTreeMap<String, Vec<String>>,
    /// 服务端配置库（redb）路径；缺省 `data/config.redb`。启动时把 data/ 下的非内容包配置
    /// （商店/危机/凭证/寻访详情/邮件种子）一次性导入，之后以库为准。
    pub config_path: Option<String>,
    pub storage: StorageConfig,
    pub capture: CaptureConfig,
    pub system_content: SystemContentConfig,
    pub log: LogConfig,
    /// 管理面配置（管理 API + Web 控制台）；缺省不监听，安全默认。
    pub manage: ManageConfig,
    /// 允许已连接本机私服的游戏客户端加载内置 Lua 诊断台。
    pub client_lua_console: bool,
}

/// 玩家分片数据库；独立业务库仍使用 redb。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShardDatabase {
    #[default]
    Redb,
    Sqlite,
}

/// 分片数据库、页缓存与启动要求；应用 WAL 与快照策略独立。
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
        Self { shard_database: ShardDatabase::Redb, config_cache_mib: 8, shard_cache_mib: None, require_shard_storage_on_start: false }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CaptureConfig {
    /// 0 = 停用本服抓包与外部记录入环。
    pub capacity: usize,
    /// 0 = 仅元数据，不保留请求/响应正文。
    pub max_body_bytes: usize,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self { capacity: 200, max_body_bytes: 16 * 1024 }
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
pub enum AssetPlatform { Windows, Android, Ios }

impl AssetPlatform {
    pub fn as_str(self) -> &'static str {
        match self { Self::Windows => "Windows", Self::Android => "Android", Self::Ios => "IOS" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetRegion { Cn, En, Jp, Kr, Tc }

impl AssetRegion {
    pub fn as_str(self) -> &'static str {
        match self { Self::Cn => "CN", Self::En => "EN", Self::Jp => "JP", Self::Kr => "KR", Self::Tc => "TC" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetMode { Current, Historical, Patch }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetConflictPolicy { Auto, Strict }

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



/// 启动前资源更新。相对路径均按进程工作目录解析。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResourceUpdateConfig {
    /// 传给 `data-package update --config` 的更新器配置路径。
    pub config: String,
    /// 已发布资源根目录；必须与更新器配置的输出根目录一致。
    pub root: String,
    /// 是否在启动时先调用更新器；false 仍会读取并校验现有 current。
    pub on_start: bool,
    /// 更新器程序；None 使用服务端可执行文件同目录的 data-package（Windows 为 .exe）。
    pub updater: Option<String>,
    /// true 时更新失败或没有已发布 current 均拒绝启动。
    pub required: bool,
}

impl Default for ResourceUpdateConfig {
    fn default() -> Self {
        Self {
            config: "config/resources.toml".to_string(),
            root: "data/resources".to_string(),
            on_start: true,
            updater: None,
            required: false,
        }
    }
}

pub use dtnext_log::Config as LogConfig;

/// 管理面默认不监听且只读。路径相对于进程工作目录。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ManageConfig {
    /// 管理面监听地址；None = 不启用管理面。
    pub listen: Option<String>,
    /// 只读模式：true 时所有写端点 403（缺省 true）。
    pub readonly: bool,
    /// token 文件路径；相对路径按进程工作目录解析。
    pub token_file: Option<String>,
    /// 浏览器会话 TTL（秒）。
    pub session_ttl_sec: u64,
    /// 允许的浏览器 Origin（逗号分隔）；空 = 只做同源/Host 校验。
    pub allowed_origins: String,
    /// 是否提供内置控制台静态资源。
    pub enable_console: bool,
    /// 允许管理员为本机 Lua 控制台签发限定用途的临时授权码。
    pub lua_console_write: bool,
    /// 请求体上限（字节）。
    pub max_body_bytes: usize,
    /// 兼容旧配置；管理端未读取此字段。
    pub audit_path: Option<String>,
    /// 兼容旧配置；管理端未读取此字段。
    pub control_db: Option<String>,
    /// 健康端点是否公开（无需 token）。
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
            audit_path: None,
            control_db: None,
            health_public: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MultiplayAuthorityConfig {
    pub endpoint: std::net::SocketAddr,
    pub native_port: u16,
    pub secret_env: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: default_listen(),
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
            multiplay_authority: None,
            multiplay_v3_listen: None,
            multiplay_v3_host: None,
            autochess_hidden_boss: None,
            admin_listen: None,
            shards: default_shards(),
            frozen_time: None,
            auth_mode: default_auth_mode(),
            user_accounts: None,
            seed_save: None,
            version_test_account_dir: None,
            version_test_account_shared: false,
            server_uid: default_server_uid(),
            dev_secret: default_dev_secret(),
            major_version: default_major_version(),
            log_dir: None,
            package: None,
            custom_content_path: None,
            stage_drop_patterns_path: None,
            rlv2_map_path: None,
            rlv2_pool_path: None,
            resource_update: None,
            asset_distribution: None,
            plugin_delivery: None,
            max_players_per_shard: default_max_players_per_shard(),
            max_hot_players_per_shard: 0,
            snapshot_interval_ms: default_snapshot_interval_ms(),
            specialization_time_zero: false,
            social_path: None,
            mail_path: None,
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
            pay_orders_path: None,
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
        }
    }
}

impl Config {
    pub fn warnings(&self) -> impl Iterator<Item = &'static str> {
        [
            self.admin_listen.as_ref().map(|_| "admin_listen 已弃用，优先于 [manage].listen；请迁移到后者"),
            self.manage.audit_path.as_ref().map(|_| "[manage].audit_path 未生效，请移除"),
            self.manage.control_db.as_ref().map(|_| "[manage].control_db 未生效，请移除"),
        ].into_iter().flatten()
    }

    /// 从 TOML 文本解析，缺省字段用默认值。
    pub fn from_toml(text: &str) -> crate::Result<Self> {
        let config: Self = toml::from_str(text).map_err(|e| crate::Error::config(e.to_string()))?;
        if !(1..=1024).contains(&config.storage.config_cache_mib)
            || config.storage.shard_cache_mib.is_some_and(|v| !(1..=1024).contains(&v))
        {
            return Err(crate::Error::config("[storage] cache sizes must be 1..=1024 MiB"));
        }
        if config.storage.shard_database == ShardDatabase::Sqlite && config.log_dir.as_deref().is_none_or(str::is_empty) {
            return Err(crate::Error::config("[storage].shard_database = sqlite requires log_dir"));
        }
        if config.storage.require_shard_storage_on_start && config.log_dir.as_deref().is_none_or(str::is_empty) {
            return Err(crate::Error::config("[storage].require_shard_storage_on_start requires log_dir"));
        }
        if config.capture.capacity > 4096 || config.capture.max_body_bytes > 256 * 1024
            || config.capture.capacity.saturating_mul(config.capture.max_body_bytes) > 64 * 1024 * 1024
        {
            return Err(crate::Error::config("[capture] limits exceeded: 4096 records, 256 KiB/body and 64 MiB retained per direction"));
        }
        if config.system_content.notice_path.as_os_str().is_empty()
            || config.system_content.marquee_path.as_os_str().is_empty()
            || config.system_content.switch_releases_path.as_os_str().is_empty()
        {
            return Err(crate::Error::config("[system_content] paths must not be empty"));
        }
        if config.custom_content_path.as_ref().is_some_and(|path| path.as_os_str().is_empty()) {
            return Err(crate::Error::config("custom_content_path must not be empty"));
        }
        config.validate_multiplay_authority()?;
        Ok(config)
    }

    /// Validate static settings without accessing a secret or connecting to
    /// an authority. This is also used by config-only checks.
    fn validate_multiplay_authority(&self) -> crate::Result<()> {
        let Some(authority) = &self.multiplay_authority else { return Ok(()) };
        if !authority.endpoint.ip().is_loopback()
            || authority.endpoint.port() == 0
            || authority.native_port == 0
            || authority.native_port == authority.endpoint.port()
        {
            return Err(crate::Error::config("[multiplay_authority] requires a loopback control address and distinct nonzero control/native ports"));
        }
        let mut env = authority.secret_env.bytes();
        if !env.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            || !env.all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(crate::Error::config("[multiplay_authority].secret_env must be an environment variable name"));
        }
        if self.multiplay_listen.is_some() {
            return Err(crate::Error::config("multiplay_listen conflicts with [multiplay_authority]"));
        }
        if self.log_dir.as_deref().is_none_or(|path| path.trim().is_empty()) {
            return Err(crate::Error::config("[multiplay_authority] requires a durable player log_dir"));
        }
        if self.version_test_account_dir.is_some() {
            return Err(crate::Error::config("[multiplay_authority] cannot share a version-test save profile"));
        }
        Ok(())
    }
}

fn default_listen() -> String {
    "127.0.0.1:8443".to_string()
}
fn default_shards() -> usize {
    0
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserAccountsConfig {
    pub store_path: String,
    pub pepper_env: String,
    pub gateway_url: String,
    pub gateway_token_env: String,
    pub agreement_version: u64,
    #[serde(default = "managed_identity_required")]
    pub require_identity: bool,
}
fn managed_identity_required() -> bool { true }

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
        self.forbidden_until.get(uid).copied().filter(|until| *until > now).unwrap_or(0)
    }
}
