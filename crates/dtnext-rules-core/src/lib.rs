//! 跨玩法共用的规则类型、内容查询、资源操作与玩家进度结算。

pub mod activity;
pub mod gallery;
pub mod backflow;
pub mod calendar;
pub mod character;
pub mod equipment;
pub mod ext;
pub mod favor;
pub mod item;
pub mod medal;
pub mod mission;
pub mod random;
pub mod report;
pub mod reset;
pub mod reward;
pub mod special_operator;
pub mod squad;
pub mod stage;
pub mod tables;

/// 启动时装配的单个配置分区，键已去掉分区前缀。
pub type ConfigBlobs = std::collections::BTreeMap<String, Vec<u8>>;

#[derive(Debug, Clone)]
pub enum RuleError {
    /// 客户端可纠正的错误（物品不足、参数非法等）→ HTTP 400 + BAD_REQUEST
    BadRequest(String),
    /// 服务端内部错误（数据损坏等）→ HTTP 500 + INTERNAL_ERROR
    Internal(String),
}

impl RuleError {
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

/// Read an ordered content string vector; missing fields and non-string entries are skipped.
pub fn str_list(record: &dtnext_data::Record<'_>, name: &str) -> Vec<String> {
    let Some(list) = record.list(name) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|i| list.str(i))
        .map(str::to_string)
        .collect()
}
