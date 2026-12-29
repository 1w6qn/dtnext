use serde::Deserialize;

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
