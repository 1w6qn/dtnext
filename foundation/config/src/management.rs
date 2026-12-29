use serde::Deserialize;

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
