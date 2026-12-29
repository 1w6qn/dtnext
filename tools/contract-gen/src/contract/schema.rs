use super::fields::{BodyDef, ResponseFieldDef};
use super::*;

#[derive(Debug, Clone, Deserialize)]
pub(super) struct EndpointDef {
    #[serde(skip)]
    pub(super) file: PathBuf,
    pub(super) service: Option<String>,
    pub(super) path: String,
    pub(super) method: String,
    #[serde(default)]
    pub(super) request: Option<String>,
    pub(super) response: String,
    pub(super) envelope: String,
    #[serde(rename = "priority", default)]
    _priority: u8,
    #[serde(default = "default_status")]
    pub(super) status: u16,
    #[serde(default = "default_state")]
    pub(super) state: String,
    #[serde(rename = "source", default)]
    _source: String,
    #[serde(default)]
    pub(super) body: Option<BodyDef>,
    pub(super) query: Option<query::QueryDef>,
    #[serde(default)]
    pub(super) response_fields: Option<Vec<ResponseFieldDef>>,
    #[serde(default)]
    pub(super) handler: Option<String>,
    #[serde(default)]
    pub(super) update: UpdateBinding,
    /// 缺省使用端点声明的请求类型。
    pub(super) input: Option<String>,
    /// 是否需要 uid/secret 鉴权（默认 true；server_time 这类公开端点为 false）。
    #[serde(default = "default_auth")]
    pub(super) auth: bool,
    /// client（默认，路径必须出现在客户端服务码面）| generic（不属服务码面，如 server_time）。
    #[serde(default)]
    pub(super) surface: Option<String>,
    /// client（默认，类型名必须是客户端类）| internal（服务端自有类型，如 server_time 的响应）。
    #[serde(default)]
    pub(super) type_source: Option<String>,
}

fn default_auth() -> bool {
    true
}

fn default_state() -> String {
    "planned".to_string()
}

fn default_status() -> u16 {
    200
}

#[derive(Debug, Deserialize)]
pub(super) struct ErrorsFile {
    #[serde(default)]
    pub(super) version: u32,
    #[serde(default)]
    pub(super) errors: Vec<ErrorDefJson>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct ErrorDefJson {
    /// 生成用的大写蛇形标识（如 BAD_REQUEST）；模板可与线上 code 不同（见 wire_code）。
    pub(super) code: String,
    pub(super) status: u16,
    /// 响应体：静态 JSON 文本，或含一个 `{msg}` 占位符的模板。
    pub(super) body: String,
    /// 线上响应体里的 `code` 字段值（缺省等于 code）。
    #[serde(default)]
    pub(super) wire_code: String,
    #[serde(default)]
    pub(super) note: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct ResultsFile {
    #[serde(default)]
    pub(super) version: u32,
    #[serde(default)]
    pub(super) results: Vec<ResultDefJson>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct ResultDefJson {
    pub(super) code: String,
    pub(super) result: i64,
    /// 固定响应体（JSON 对象，必须含与该定义一致的 result）。
    pub(super) body: String,
    #[serde(default)]
    pub(super) note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Method {
    Get,
    Post,
}

impl Method {
    pub(super) fn parse(raw: &str) -> Result<Self> {
        match raw.to_ascii_uppercase().as_str() {
            "GET" => Ok(Method::Get),
            "POST" => Ok(Method::Post),
            other => bail!("unsupported HTTP method: {other}"),
        }
    }
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Envelope {
    Plain,
    Delta,
    Init,
}

impl Envelope {
    pub(super) fn parse(raw: &str) -> Result<Self> {
        match raw {
            "plain" => Ok(Envelope::Plain),
            "delta" => Ok(Envelope::Delta),
            "init" => Ok(Envelope::Init),
            other => bail!("unsupported envelope kind: {other}"),
        }
    }
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Envelope::Plain => "plain",
            Envelope::Delta => "delta",
            Envelope::Init => "init",
        }
    }
}
