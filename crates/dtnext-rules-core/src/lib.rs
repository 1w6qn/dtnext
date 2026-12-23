pub mod activity;
pub mod backflow;
pub mod gallery;
include!("calendar_reset.rs");
pub mod character;
pub mod drop_catalog;
pub mod equipment;
pub mod ext;
pub mod favor;
include!("tables_core.rs");
pub mod item;
pub mod medal;
pub mod mission;
pub mod prelude;
pub mod random;
pub mod report;
pub mod reward;
pub mod special_operator;
pub mod squad;
pub mod stage;

/// 启动时装配的单个配置分区，键已去掉分区前缀。
pub type ConfigBlobs = std::collections::BTreeMap<String, Vec<u8>>;

pub type RuleResult<T = ()> = Result<T, RuleError>;

/// Process-scoped input shared by pure rules. Compare the actual bytes when two
/// independently assembled consumers try to install different catalogs.
pub struct RuleCatalog<T> {
    name: &'static str,
    data: std::sync::OnceLock<(Box<[u8]>, T)>,
}

impl<T> RuleCatalog<T> {
    pub const fn new(name: &'static str) -> Self {
        Self { name, data: std::sync::OnceLock::new() }
    }

    pub fn get(&self) -> RuleResult<&T> {
        self.data.get().map(|(_, value)| value)
            .ok_or_else(|| RuleError::internal(format!("规则目录未装配：{}", self.name)))
    }

    pub fn install(&self, bytes: Vec<u8>, parse: impl FnOnce(&[u8]) -> RuleResult<T>) -> RuleResult<&T> {
        let same_input = |input: &[u8]| {
            let (active, value) = self.data.get().or_internal("规则目录未装配")?;
            RuleError::internal_if(active.as_ref() != input, &format!("同一进程不能混用不同的 {}", self.name))?;
            Ok(value)
        };
        if self.data.get().is_some() {
            return same_input(&bytes);
        }
        let value = parse(&bytes)?;
        match self.data.set((bytes.into_boxed_slice(), value)) {
            Ok(()) => self.get(),
            Err((other, _)) => same_input(&other),
        }
    }
}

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
