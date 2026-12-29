pub mod activity;
pub mod backflow;
pub mod battle_stats;
pub mod gallery;
pub mod calendar;
pub mod reset;
pub mod character;
pub mod equipment;
pub mod ext;
pub mod favor;
pub mod gamedata;
pub mod tables;
pub mod item;
pub mod medal;
pub mod mission;
pub mod prelude;
pub mod random;
#[cfg(feature = "battle-report")]
pub mod report;
pub mod reward;
pub mod special_operator;
pub mod squad;
pub mod stage;

/// 启动时装配的单个配置分区，键已去掉分区前缀。
pub type ConfigBlobs = std::collections::BTreeMap<String, Vec<u8>>;

pub type RuleResult<T = ()> = Result<T, RuleError>;

#[derive(Debug, Clone)]
pub enum RuleError {
    BadRequest(String),
    Internal(String),
}

impl RuleError {
    pub fn reject_if(condition: bool, message: &str) -> RuleResult {
        (!condition).then_some(()).or_bad_request(message)
    }

    pub fn internal_if(condition: bool, message: &str) -> RuleResult {
        (!condition).then_some(()).or_internal(message)
    }

    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::BadRequest(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::Internal(msg.into())
    }

    pub fn status(&self) -> u16 {
        match self {
            Self::BadRequest(_) => 400,
            Self::Internal(_) => 500,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::BadRequest(_) => "BAD_REQUEST",
            Self::Internal(_) => "INTERNAL_ERROR",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::BadRequest(msg) | Self::Internal(msg) => msg,
        }
    }
}

impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for RuleError {}

pub trait RuleOptionExt<T> {
    fn or_bad_request(self, message: &str) -> RuleResult<T>;
    fn or_internal(self, message: &str) -> RuleResult<T>;
}

impl<T> RuleOptionExt<T> for Option<T> {
    fn or_bad_request(self, message: &str) -> RuleResult<T> {
        self.ok_or_else(|| RuleError::bad_request(message))
    }

    fn or_internal(self, message: &str) -> RuleResult<T> {
        self.ok_or_else(|| RuleError::internal(message))
    }
}

impl From<anyhow::Error> for RuleError {
    fn from(err: anyhow::Error) -> Self {
        Self::Internal(err.to_string())
    }
}

impl From<serde_json::Error> for RuleError {
    fn from(err: serde_json::Error) -> Self {
        Self::Internal(err.to_string())
    }
}

pub fn str_list(record: &dtnext_data::Record<'_>, name: &str) -> Vec<String> {
    dtnext_data::record::strings(record.list(name))
        .map(str::to_owned)
        .collect()
}
