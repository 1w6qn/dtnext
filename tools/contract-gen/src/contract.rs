//! 输入清单和完成全局校验后的契约模型。

mod render;
mod report;
mod validate;
mod query;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{de::DeserializeOwned, Deserialize};

#[derive(Deserialize)]
struct Manifest {
    version: u32,
    files: Vec<PathBuf>,
}

pub(crate) struct Contracts {
    manifest_version: u32,
    rows: Vec<Row>,
    declarations: Declarations,
    surface: Vec<SurfaceRow>,
    surface_version: u32,
    surface_source: String,
    type_map: TypeMapFile,
    errors: Vec<ErrorRow>,
    errors_version: u32,
    results: Vec<ResultDefJson>,
    results_version: u32,
}

impl Contracts {
    pub(crate) fn load(
        manifest_path: &Path,
        surface_path: &Path,
        type_map_path: &Path,
        errors_path: &Path,
        results_path: &Path,
    ) -> Result<Self> {
        let manifest: Manifest = read_json(manifest_path)?;
        if manifest.files.is_empty() {
            bail!(
                "endpoint manifest has no domain files: {}",
                manifest_path.display()
            );
        }
        let base = manifest_path.parent().unwrap_or(Path::new("."));
        let mut endpoints = Vec::new();
        for file in &manifest.files {
            let domain: Vec<EndpointDef> = read_json(&base.join(file))?;
            endpoints.extend(domain);
        }
        let rows = validate::build_rows(&endpoints)?;
        drop(endpoints);
        let declarations = validate::declarations(&rows)?;
        let surface_file: SurfaceFile = read_json(surface_path)?;
        let surface = validate::build_surface(surface_file.codes, &rows)?;
        let type_map = read_json(type_map_path)?;
        validate::validate_types(&rows, &type_map)?;
        let errors_file: ErrorsFile = read_json(errors_path)?;
        let results_file: ResultsFile = read_json(results_path)?;
        Ok(Self {
            manifest_version: manifest.version,
            rows,
            declarations,
            surface,
            surface_version: surface_file.version,
            surface_source: surface_file.source,
            type_map,
            errors: validate::build_errors(&errors_file)?,
            errors_version: errors_file.version,
            results: validate::build_results(&results_file)?,
            results_version: results_file.version,
        })
    }

    pub(crate) fn summary(&self) -> String {
        format!(
            "{} endpoints, {} service codes, {} covered, {} type mappings, {} error definitions, {} business results",
            self.rows.len(), self.surface.len(), self.surface.iter().filter(|code| code.implemented).count(),
            self.type_map.mappings.len(), self.errors.len(), self.results.len()
        )
    }
}

#[derive(Default)]
struct Declarations {
    handlers: Vec<HandlerDecl>,
    request_rows: Vec<usize>,
    response_functions: Vec<(usize, String)>,
}

#[derive(Clone, PartialEq, Eq)]
struct HandlerDecl {
    name: String,
    variant: String,
    domain: String,
    action: String,
    input: HandlerInput,
}

#[derive(Clone, PartialEq, Eq)]
enum HandlerInput {
    Get(Option<query::QueryDef>),
    Post(PostInput),
}

#[derive(Clone, PartialEq, Eq)]
enum PostInput {
    Request(String),
    Fallible(String),
    Raw,
    Ignored,
}

fn handler_variant(name: &str) -> String {
    name.split(['-', ':', '_'])
        .filter_map(|part| {
            let mut chars = part.chars();
            Some(chars.next()?.to_ascii_uppercase().to_string() + chars.as_str())
        })
        .collect()
}

fn read_json<T: DeserializeOwned + 'static>(path: &Path) -> Result<T> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    dtnext_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))
}

/// 客户端 ServiceCode 面清单（contracts/service-codes.json）。
#[derive(Debug, Deserialize)]
struct SurfaceFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    source: String,
    #[serde(default)]
    codes: Vec<SurfaceCodeDef>,
}

#[derive(Debug, Clone, Deserialize)]
struct SurfaceCodeDef {
    /// 客户端常量名（如 BUILDING_SYNC）。
    code: String,
    /// 归一化路径（生成器会再归一化并校验）。
    path: String,
    /// 原始字面量：可能无前导 /、带尾随空格（归一化前的证据）。
    #[serde(default)]
    raw_path: String,
    /// exact | segment | loose | missing
    #[serde(rename = "match", default = "default_match_kind")]
    match_kind: String,
    /// 同批路由统计命中的条数。
    #[serde(default)]
    refs: u32,
    #[serde(default)]
    note: String,
}

fn default_match_kind() -> String {
    "exact".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceKind {
    Exact,
    Segment,
    Loose,
    Missing,
}

impl SurfaceKind {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "exact" => Ok(Self::Exact),
            "segment" => Ok(Self::Segment),
            "loose" => Ok(Self::Loose),
            "missing" => Ok(Self::Missing),
            other => bail!("unsupported service-code match kind: {other}"),
        }
    }
    fn rust(self) -> &'static str {
        match self {
            Self::Exact => "MatchKind::Exact",
            Self::Segment => "MatchKind::Segment",
            Self::Loose => "MatchKind::Loose",
            Self::Missing => "MatchKind::Missing",
        }
    }
}

struct SurfaceRow {
    code: String,
    path: String,
    kind: SurfaceKind,
    refs: u32,
    implemented: bool,
}

/// 客户端类型映射清单（contracts/type-map.json）：服务路径 -> 请求/响应类。
#[derive(Debug, Default, Deserialize)]
struct TypeMapFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    source: String,
    #[serde(default)]
    stats: TypeMapStats,
    #[serde(default)]
    mappings: Vec<TypeMapEntry>,
}

#[derive(Debug, Default, Deserialize)]
struct TypeMapStats {
    #[serde(default)]
    files: usize,
    #[serde(default)]
    classes: usize,
    #[serde(default)]
    both: usize,
    #[serde(default)]
    unmatched: usize,
    #[serde(default)]
    bind_pairs: usize,
    #[serde(default)]
    bind_hits: usize,
}

#[derive(Debug, Clone, Deserialize)]
struct TypeMapEntry {
    path: String,
    #[serde(default)]
    request: Option<TypeRefDef>,
    #[serde(default)]
    response: Option<TypeRefDef>,
    #[serde(default)]
    envelope: String,
}

#[derive(Debug, Clone, Deserialize)]
struct TypeRefDef {
    class: String,
    #[serde(default)]
    confidence: String,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    fields: Vec<FieldInfoDef>,
}

#[derive(Debug, Clone, Deserialize)]
struct FieldInfoDef {
    name: String,
    #[serde(default)]
    ty: String,
}

/// 请求体描述：决定生成的 `parse` 的宽松程度与字段提取方式。
#[derive(Debug, Clone, Deserialize)]
struct BodyDef {
    /// lenient | nullable-object | optional-object | strict-object | json-object
    mode: String,
    #[serde(default)]
    fields: Vec<FieldDef>,
}

#[derive(Debug, Clone, Deserialize)]
struct FieldDef {
    /// Rust 字段名（snake_case），生成到请求 struct 上。
    name: String,
    /// JSON 线名：第一个是主名，其余是客户端版本差异的兼容别名。
    wire: Vec<String>,
    /// string | string-or-number | i64 | i64-list | string-list
    ty: String,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    read: FieldRead,
    /// client（默认，必须是客户端类字段）| compat（客户端类没有该字段，为兼容其它客户端保留）。
    #[serde(default)]
    source: Option<String>,
    /// 值域约束（可选）：整数 min/max、字符串 non-empty/len-max。违反 → 400（与类型错误同层）。
    #[serde(default)]
    check: Option<CheckDef>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum FieldRead {
    #[default]
    Validate,
    Project,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
struct CheckDef {
    #[serde(default)]
    min: Option<i64>,
    #[serde(default)]
    max: Option<i64>,
    #[serde(default)]
    non_empty: Option<bool>,
    #[serde(default)]
    len_max: Option<usize>,
}

impl CheckDef {
    fn has_integer_bounds(&self) -> bool {
        self.min.is_some() || self.max.is_some()
    }
    fn has_string_bounds(&self) -> bool {
        self.non_empty.is_some() || self.len_max.is_some()
    }
}

/// 响应体结构（可选）：声明顶层字段顺序与种类，由生成器产出 `response::<handler>_body`。
#[derive(Debug, Clone, Deserialize)]
struct ResponseDef {
    encoder: Option<String>,
    fields: Vec<ResponseFieldDef>,
}

#[derive(Debug, Clone, Deserialize)]
struct ResponseFieldDef {
    /// 生成函数参数名（snake_case，delta 字段除外）；默认同时是 JSON 顶层字段名。
    name: String,
    /// JSON 顶层字段名；与参数名不同时用它（例如 Rust 关键字 "box"）。
    #[serde(default)]
    wire: Option<String>,
    /// i64 | bool | json | optional-json | delta
    kind: String,
    /// client（默认，必须是客户端响应类字段）| compat（客户端类没有、为兼容保留）。
    #[serde(default)]
    source: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RespKind {
    I64,
    Bool,
    Json,
    OptionalJson,
    Delta,
}

impl RespKind {
    fn parse(text: &str) -> Result<Self> {
        Ok(match text {
            "i64" => RespKind::I64,
            "bool" => RespKind::Bool,
            "json" => RespKind::Json,
            "optional-json" => RespKind::OptionalJson,
            "delta" => RespKind::Delta,
            other => bail!("unsupported response field kind: {other}"),
        })
    }

    fn rust_type(self) -> &'static str {
        match self {
            RespKind::I64 => "i64",
            RespKind::Bool => "bool",
            RespKind::Json => "&[u8]",
            RespKind::OptionalJson => "Option<&[u8]>",
            RespKind::Delta => "&[u8]",
        }
    }

    fn part(self) -> &'static str {
        match self {
            RespKind::I64 => "Part::I64",
            RespKind::Bool => "Part::Bool",
            RespKind::Json => "Part::Json",
            RespKind::OptionalJson => "Part::OptionalJson",
            RespKind::Delta => "Part::Delta",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GenBodyMode {
    Lenient,
    NullableObject,
    OptionalObject,
    StrictObject,
    JsonObject,
}

impl GenBodyMode {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "lenient" => Ok(Self::Lenient),
            "nullable-object" => Ok(Self::NullableObject),
            "optional-object" => Ok(Self::OptionalObject),
            "strict-object" => Ok(Self::StrictObject),
            "json-object" => Ok(Self::JsonObject),
            other => bail!("unsupported body mode: {other}"),
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Lenient => "lenient",
            Self::NullableObject => "nullable-object",
            Self::OptionalObject => "optional-object",
            Self::StrictObject => "strict-object",
            Self::JsonObject => "json-object",
        }
    }
    fn rust(self) -> &'static str {
        match self {
            Self::Lenient => "BodyMode::Lenient",
            Self::NullableObject => "BodyMode::NullableObject",
            Self::OptionalObject => "BodyMode::OptionalObject",
            Self::StrictObject => "BodyMode::StrictObject",
            Self::JsonObject => "BodyMode::JsonObject",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldTy {
    Str,
    NullableStr,
    StrOrNumber,
    StrOrInteger,
    I64,
    I64List,
    StringList,
    I64Items,
    StringItems,
    Json,
    Bool,
}

impl FieldTy {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "string" => Ok(Self::Str),
            "string-or-null" => Ok(Self::NullableStr),
            "string-or-number" => Ok(Self::StrOrNumber),
            "string-or-integer" => Ok(Self::StrOrInteger),
            "i64" => Ok(Self::I64),
            "i64-list" => Ok(Self::I64List),
            "string-list" => Ok(Self::StringList),
            "i64-items" => Ok(Self::I64Items),
            "string-items" => Ok(Self::StringItems),
            "json" => Ok(Self::Json),
            "bool" => Ok(Self::Bool),
            other => bail!("unsupported body field type: {other}"),
        }
    }
    fn rust_type(self, optional: bool) -> &'static str {
        let base = match self {
            Self::Str | Self::StrOrNumber | Self::StrOrInteger => "String",
            Self::NullableStr => "Option<String>",
            Self::I64 => "i64",
            Self::I64List => "Vec<i64>",
            Self::StringList => "Vec<String>",
            Self::I64Items => "Vec<Option<i64>>",
            Self::StringItems => "Vec<Option<String>>",
            Self::Json => "serde_json::Value",
            Self::Bool => "bool",
        };
        if !optional {
            return base;
        }
        match self {
            Self::Str | Self::StrOrNumber | Self::StrOrInteger => "Option<String>",
            Self::NullableStr => "Option<String>",
            Self::I64 => "Option<i64>",
            Self::I64List => "Option<Vec<i64>>",
            Self::StringList => "Option<Vec<String>>",
            Self::I64Items => "Option<Vec<Option<i64>>>",
            Self::StringItems => "Option<Vec<Option<String>>>",
            Self::Json => "serde_json::Value",
            Self::Bool => "Option<bool>",
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Str => "string",
            Self::NullableStr => "string-or-null",
            Self::StrOrNumber => "string-or-number",
            Self::StrOrInteger => "string-or-integer",
            Self::I64 => "i64",
            Self::I64List => "i64-list",
            Self::StringList => "string-list",
            Self::I64Items => "i64-items",
            Self::StringItems => "string-items",
            Self::Json => "json",
            Self::Bool => "bool",
        }
    }
    fn projection(self) -> Option<&'static str> {
        match self {
            Self::Str => Some("project_string"),
            Self::I64 => Some("project_i64"),
            Self::I64List => Some("project_i64_list"),
            Self::StringList => Some("project_string_list"),
            Self::I64Items => Some("project_i64_items"),
            Self::StringItems => Some("project_string_items"),
            _ => None,
        }
    }
    fn accessor(self, required: bool) -> &'static str {
        match (self, required) {
            (Self::Str, false) => "string",
            (Self::Str, true) => "required_string",
            (Self::NullableStr, false) => "nullable_string",
            (Self::NullableStr, true) => "required_nullable_string",
            (Self::StrOrInteger, false) => "string_or_integer",
            (Self::StrOrInteger, true) => "required_string_or_integer",
            (Self::StrOrNumber, false) => "string_or_number",
            (Self::StrOrNumber, true) => "required_string",
            (Self::I64, false) => "i64",
            (Self::I64, true) => "required_i64",
            (Self::I64List, false) => "i64_list",
            (Self::I64List, true) => "required_i64_list",
            (Self::StringList, false) => "string_list",
            (Self::StringList, true) => "required_string_list",
            (Self::Json, false) => "json",
            (Self::Json, true) => "required_json",
            (Self::Bool, false) => "bool",
            (Self::Bool, true) => "required_bool",
            (Self::I64Items | Self::StringItems, _) => unreachable!("item projections have their own reader"),
        }
    }
}

#[derive(PartialEq, Eq)]
struct BodyRow {
    mode: GenBodyMode,
    fields: Vec<FieldRow>,
}

#[derive(PartialEq, Eq)]
struct FieldRow {
    name: String,
    wire: Vec<String>,
    ty: FieldTy,
    required: bool,
    read: FieldRead,
    /// 是否必须在客户端请求类里存在同名字段。
    client: bool,
    /// 值域约束（生成到 parse 里）。
    check: Option<CheckDef>,
}
#[derive(Debug, Clone, Deserialize)]
struct EndpointDef {
    service: String,
    path: String,
    method: String,
    #[serde(default)]
    request: Option<String>,
    response: String,
    envelope: String,
    #[serde(default)]
    priority: u8,
    /// 成功响应状态码（200 普通端点 / 202 building 批量端点）。
    #[serde(default = "default_status")]
    status: u16,
    #[serde(default = "default_state")]
    state: String,
    #[serde(default)]
    source: String,
    /// 请求体描述（可选）：有它才生成 parse 与字段提取。
    #[serde(default)]
    body: Option<BodyDef>,
    query: Option<query::QueryDef>,
    /// 响应体描述（可选）：有它才生成 `response::<handler>_body` 编码器。
    #[serde(default)]
    response_layout: Option<ResponseDef>,
    /// 网络绑定的 module::action 路径。
    #[serde(default)]
    handler: Option<String>,
    /// 缺省使用端点声明的请求类型。
    input: Option<String>,
    /// 是否需要 uid/secret 鉴权（默认 true；server_time 这类公开端点为 false）。
    #[serde(default = "default_auth")]
    auth: bool,
    /// client（默认，路径必须出现在客户端服务码面）| generic（不属服务码面，如 server_time）。
    #[serde(default)]
    surface: Option<String>,
    /// client（默认，类型名必须是客户端类）| internal（服务端自有类型，如 server_time 的响应）。
    #[serde(default)]
    type_source: Option<String>,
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

/// 统一错误响应清单（contracts/errors.json）：生成 `dtnext_contract::errors`。
#[derive(Debug, Deserialize)]
struct ErrorsFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    errors: Vec<ErrorDefJson>,
}

#[derive(Debug, Clone, Deserialize)]
struct ErrorDefJson {
    /// 生成用的大写蛇形标识（如 BAD_REQUEST）；模板可与线上 code 不同（见 wire_code）。
    code: String,
    /// HTTP 状态码（4xx/5xx）。
    status: u16,
    /// 响应体：静态 JSON 文本，或含一个 `{msg}` 占位符的模板。
    body: String,
    /// 线上响应体里的 `code` 字段值（缺省等于 code）。
    #[serde(default)]
    wire_code: String,
    #[serde(default)]
    note: String,
}

/// 校验后的错误定义。
#[derive(Debug, Clone)]
struct ErrorRow {
    code: String,
    status: u16,
    body: String,
    wire_code: String,
    /// body 含 `{msg}` 时为模板（否则 None）。
    template: Option<String>,
    note: String,
}

/// 业务 result 码清单（contracts/results.json）：生成 `dtnext_contract::results`。
#[derive(Debug, Deserialize)]
struct ResultsFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    results: Vec<ResultDefJson>,
}

#[derive(Debug, Clone, Deserialize)]
struct ResultDefJson {
    /// 生成用的大写蛇形标识（如 LOGIN_INVALID_TOKEN）。
    code: String,
    /// 响应体里的 `result` 数值（HTTP 200）。
    result: i64,
    /// 固定响应体（JSON 对象，必须含与该定义一致的 result）。
    body: String,
    #[serde(default)]
    note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Method {
    Get,
    Post,
}

impl Method {
    fn parse(raw: &str) -> Result<Self> {
        match raw.to_ascii_uppercase().as_str() {
            "GET" => Ok(Method::Get),
            "POST" => Ok(Method::Post),
            other => bail!("unsupported HTTP method: {other}"),
        }
    }
    fn rust(self) -> &'static str {
        match self {
            Method::Get => "Method::Get",
            Method::Post => "Method::Post",
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Envelope {
    Plain,
    Delta,
    Init,
}

impl Envelope {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "plain" => Ok(Envelope::Plain),
            "delta" => Ok(Envelope::Delta),
            "init" => Ok(Envelope::Init),
            other => bail!("unsupported envelope kind: {other}"),
        }
    }
    fn rust(self) -> &'static str {
        match self {
            Envelope::Plain => "EnvelopeKind::Plain",
            Envelope::Delta => "EnvelopeKind::Delta",
            Envelope::Init => "EnvelopeKind::Init",
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Envelope::Plain => "plain",
            Envelope::Delta => "delta",
            Envelope::Init => "init",
        }
    }
}

#[derive(Debug, Clone)]
struct ResponseFieldRow {
    /// 生成函数参数名（delta 字段除外）。
    name: String,
    /// 响应 JSON 的顶层字段名。
    wire: String,
    kind: RespKind,
    client: bool,
}

struct Row {
    service: String,
    path: String,
    method: Method,
    request: Option<String>,
    response: String,
    envelope: Envelope,
    priority: u8,
    /// 成功响应状态码（200 / 202）。
    status: u16,
    implemented: bool,
    source: String,
    body: Option<BodyRow>,
    /// 响应体字段顺序（声明的顶层键）。
    response_layout: Option<Vec<ResponseFieldRow>>,
    encoder: Option<String>,
    handler: Option<HandlerDecl>,
    auth: bool,
    /// 是否要求该路径能对上客户端 ServiceCode（generic 端点不要求）。
    client_surface: bool,
    /// client | internal：类型名是否必须是客户端契约类。
    type_source: String,
}
