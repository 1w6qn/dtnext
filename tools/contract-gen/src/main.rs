//! contract-gen：把 contracts/endpoints.json 生成为 Rust 契约表。
//!
//! 用法：
//!   contract-gen --manifest contracts/endpoints.json --out crates/dtnext-contract/src/generated.rs
//!   contract-gen --manifest contracts/endpoints.json --out ... --check   # CI/本地校验是否最新

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::Parser;
use serde::Deserialize;

#[derive(Debug, Parser)]
#[command(name = "contract-gen", about = "DoctorateNext contract generator (M0)")]
struct Args {
    #[arg(long, default_value = "contracts/endpoints.json")]
    manifest: PathBuf,
    #[arg(long, default_value = "crates/dtnext-contract/src/generated.rs")]
    out: PathBuf,
    /// 客户端 ServiceCode 面清单：用于路径校验与覆盖率报告。
    #[arg(long, default_value = "contracts/service-codes.json")]
    surface: PathBuf,
    /// 客户端路径 -> 请求/响应类映射（type-map-gen 生成）：用于类型名校验。
    #[arg(long, default_value = "contracts/type-map.json")]
    type_map: PathBuf,
    /// 统一错误响应清单（code -> HTTP status + body）：生成 dtnext_contract::errors。
    #[arg(long, default_value = "contracts/errors.json")]
    errors: PathBuf,
    /// 业务 result 码清单（HTTP 200 + 固定 {"result":N} 响应体）：生成 dtnext_contract::results。
    #[arg(long, default_value = "contracts/results.json")]
    results: PathBuf,
    /// 只校验输出是否与生成结果一致（不一致退出码 1）
    #[arg(long)]
    check: bool,
    /// 打印按域覆盖率报告后退出（不写文件）。
    #[arg(long)]
    report: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct Manifest {
    version: u32,
    #[serde(default)]
    endpoints: Vec<EndpointDef>,
}

/// 客户端 ServiceCode 面清单（contracts/service-codes.json）：348 个全局服务码。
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
    /// lenient | nullable-object | optional-object | strict-object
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
    /// client（默认，必须是客户端类字段）| compat（客户端类没有该字段，为兼容其它客户端保留）。
    #[serde(default)]
    source: Option<String>,
    /// 值域约束（可选）：整数 min/max、字符串 non-empty/len-max。违反 → 400（与类型错误同层）。
    #[serde(default)]
    check: Option<CheckDef>,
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
}

impl GenBodyMode {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "lenient" => Ok(Self::Lenient),
            "nullable-object" => Ok(Self::NullableObject),
            "optional-object" => Ok(Self::OptionalObject),
            "strict-object" => Ok(Self::StrictObject),
            other => bail!("unsupported body mode: {other}"),
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Lenient => "lenient",
            Self::NullableObject => "nullable-object",
            Self::OptionalObject => "optional-object",
            Self::StrictObject => "strict-object",
        }
    }
    fn rust(self) -> &'static str {
        match self {
            Self::Lenient => "BodyMode::Lenient",
            Self::NullableObject => "BodyMode::NullableObject",
            Self::OptionalObject => "BodyMode::OptionalObject",
            Self::StrictObject => "BodyMode::StrictObject",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldTy {
    Str,
    NullableStr,
    StrOrNumber,
    I64,
    I64List,
    StringList,
    Json,
    Bool,
}

impl FieldTy {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "string" => Ok(Self::Str),
            "string-or-null" => Ok(Self::NullableStr),
            "string-or-number" => Ok(Self::StrOrNumber),
            "i64" => Ok(Self::I64),
            "i64-list" => Ok(Self::I64List),
            "string-list" => Ok(Self::StringList),
            "json" => Ok(Self::Json),
            "bool" => Ok(Self::Bool),
            other => bail!("unsupported body field type: {other}"),
        }
    }
    fn rust_type(self, optional: bool) -> &'static str {
        let base = match self {
            Self::Str | Self::StrOrNumber => "String",
            Self::NullableStr => "Option<String>",
            Self::I64 => "i64",
            Self::I64List => "Vec<i64>",
            Self::StringList => "Vec<String>",
            Self::Json => "serde_json::Value",
            Self::Bool => "bool",
        };
        if !optional {
            return base;
        }
        match self {
            Self::Str | Self::StrOrNumber => "Option<String>",
            Self::NullableStr => "Option<String>",
            Self::I64 => "Option<i64>",
            Self::I64List => "Option<Vec<i64>>",
            Self::StringList => "Option<Vec<String>>",
            Self::Json => "serde_json::Value",
            Self::Bool => "Option<bool>",
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Str => "string",
            Self::NullableStr => "string-or-null",
            Self::StrOrNumber => "string-or-number",
            Self::I64 => "i64",
            Self::I64List => "i64-list",
            Self::StringList => "string-list",
            Self::Json => "json",
            Self::Bool => "bool",
        }
    }
    fn accessor(self, required: bool) -> &'static str {
        match (self, required) {
            (Self::Str, false) => "string",
            (Self::Str, true) => "required_string",
            (Self::NullableStr, false) => "nullable_string",
            (Self::NullableStr, true) => "required_nullable_string",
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
        }
    }
}

fn handler_variant(name: &str) -> String {
    name.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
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
    /// 响应体描述（可选）：有它才生成 `response::<handler>_body` 编码器。
    #[serde(default)]
    response_layout: Option<ResponseDef>,
    /// 业务 handler 名（kebab-case，实现端点必填）：生成 Handler 枚举与路由表用。
    #[serde(default)]
    handler: Option<String>,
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

fn is_handler_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn is_rust_ident(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn normalize_service(raw: &str) -> String {
    if raw.starts_with('/') {
        raw.to_string()
    } else {
        format!("/{}", raw.trim_start_matches('/'))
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
    handler: Option<String>,
    auth: bool,
    /// 是否要求该路径能对上客户端 ServiceCode（generic 端点不要求）。
    client_surface: bool,
    /// client | internal：类型名是否必须是客户端契约类。
    type_source: String,
}

/// 值域约束必须与该字段类型相容（fail-closed：写错组合直接让生成失败）。
fn validate_check(check: &CheckDef, ty: FieldTy, name: &str, path: &str) -> Result<()> {
    match ty {
        FieldTy::StrOrNumber => {
            bail!(
                "body field {name} in {path} is string-or-number; value checks are not supported"
            );
        }
        FieldTy::I64 => {
            if check.has_string_bounds() {
                bail!("body field {name} in {path} is numeric but declares string checks");
            }
        }
        FieldTy::Str | FieldTy::NullableStr => {
            if check.has_integer_bounds() {
                bail!("body field {name} in {path} is a string but declares min/max");
            }
        }
        FieldTy::I64List | FieldTy::StringList => {
            bail!("body field {name} in {path} is a list; list checks are not supported yet");
        }
        FieldTy::Json | FieldTy::Bool => {
            bail!("body field {name} in {path} has no supported value checks");
        }
    }
    if let (Some(min), Some(max)) = (check.min, check.max) {
        if min > max {
            bail!("body field {name} in {path} declares min {min} > max {max}");
        }
    }
    if let Some(limit) = check.len_max {
        if limit == 0 {
            bail!("body field {name} in {path} declares len_max = 0");
        }
    }
    Ok(())
}

fn build_rows(manifest: &Manifest) -> Result<Vec<Row>> {
    let mut rows = Vec::with_capacity(manifest.endpoints.len());
    let mut seen: BTreeSet<(String, Method)> = BTreeSet::new();
    for e in &manifest.endpoints {
        if e.path.is_empty() || !e.path.starts_with('/') {
            bail!("endpoint path must start with '/': {}", e.path);
        }
        let method = Method::parse(&e.method)?;
        if !seen.insert((e.path.clone(), method)) {
            bail!("duplicate endpoint: {} {}", method.as_str(), e.path);
        }
        let envelope = Envelope::parse(&e.envelope)?;
        let body = match &e.body {
            None => None,
            Some(def) => {
                if e.request.is_none() {
                    bail!("endpoint {} declares a body but no request type", e.path);
                }
                let mode = GenBodyMode::parse(&def.mode)?;
                let mut fields = Vec::with_capacity(def.fields.len());
                let mut seen_names: BTreeSet<String> = BTreeSet::new();
                let mut seen_wire: BTreeSet<String> = BTreeSet::new();
                for f in &def.fields {
                    if !is_rust_ident(&f.name) {
                        bail!(
                            "body field name must be a snake_case Rust identifier: {}",
                            f.name
                        );
                    }
                    if !seen_names.insert(f.name.clone()) {
                        bail!("duplicate body field in {}: {}", e.path, f.name);
                    }
                    if f.wire.is_empty() {
                        bail!(
                            "body field {} in {} needs at least one wire name",
                            f.name,
                            e.path
                        );
                    }
                    for wire in &f.wire {
                        if wire.is_empty() {
                            bail!("body field {} in {} has an empty wire name", f.name, e.path);
                        }
                        if !seen_wire.insert(wire.clone()) {
                            bail!("duplicate wire name {wire} in {}", e.path);
                        }
                    }
                    if f.required && matches!(FieldTy::parse(&f.ty)?, FieldTy::StrOrNumber) {
                        // 参考实现里这些字段都不是必填；留着以防以后写错。
                        bail!(
                            "required string-or-number field is not supported: {}",
                            f.name
                        );
                    }
                    let field_ty = FieldTy::parse(&f.ty)?;
                    if let Some(check) = &f.check {
                        validate_check(check, field_ty, &f.name, &e.path)?;
                    }
                    let client = match f.source.as_deref() {
                        None | Some("client") => true,
                        Some("compat") => false,
                        Some(other) => bail!(
                            "body field {} in {} has unsupported source: {other}",
                            f.name,
                            e.path
                        ),
                    };
                    fields.push(FieldRow {
                        name: f.name.clone(),
                        wire: f.wire.clone(),
                        ty: field_ty,
                        required: f.required,
                        client,
                        check: f.check.clone(),
                    });
                }
                Some(BodyRow { mode, fields })
            }
        };
        let response_layout = match &e.response_layout {
            None => None,
            Some(def) => {
                if e.state != "implemented" {
                    bail!(
                        "planned endpoint {} must not declare a response layout",
                        e.path
                    );
                }
                if def.fields.is_empty() {
                    bail!("response layout in {} has no fields", e.path);
                }
                let mut fields = Vec::with_capacity(def.fields.len());
                let mut seen_names: BTreeSet<String> = BTreeSet::new();
                let mut seen_wire: BTreeSet<String> = BTreeSet::new();
                let mut deltas = 0usize;
                for f in &def.fields {
                    if f.name.is_empty()
                        || !f
                            .name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_')
                        || f.name.starts_with(|c: char| c.is_ascii_digit())
                    {
                        bail!(
                            "response field name must be alphanumeric/underscore: {}",
                            f.name
                        );
                    }
                    if !seen_names.insert(f.name.clone()) {
                        bail!("duplicate response field in {}: {}", e.path, f.name);
                    }
                    let kind = RespKind::parse(&f.kind)?;
                    let wire = f.wire.clone().unwrap_or_else(|| f.name.clone());
                    if wire.is_empty() {
                        bail!(
                            "response field {} in {} has an empty wire name",
                            f.name,
                            e.path
                        );
                    }
                    let client = match f.source.as_deref() {
                        None | Some("client") => true,
                        Some("compat") => false,
                        Some(other) => bail!(
                            "response field {} in {} has unsupported source: {other}",
                            f.name,
                            e.path
                        ),
                    };
                    if kind == RespKind::Delta {
                        if wire != "playerDataDelta" {
                            bail!(
                                "delta response field in {} must use wire name playerDataDelta (found {wire})",
                                e.path
                            );
                        }
                        deltas += 1;
                    } else if !is_rust_ident(&f.name) {
                        bail!(
                            "response field {} in {} is used as a function parameter and must be snake_case",
                            f.name,
                            e.path
                        );
                    }
                    if !seen_wire.insert(wire.clone()) {
                        bail!("duplicate response wire name {wire} in {}", e.path);
                    }
                    fields.push(ResponseFieldRow {
                        name: f.name.clone(),
                        wire,
                        kind,
                        client,
                    });
                }
                // delta envelope 必须恰好一个 playerDataDelta；plain/init 只允许至多一个
                // （官方无 delta 基类的响应可以不带 playerDataDelta，见 /social/getFriendAndRequestSendList）。
                if envelope == Envelope::Delta && deltas != 1 {
                    bail!(
                        "delta endpoint {} response layout must declare exactly one delta field (found {deltas})",
                        e.path
                    );
                }
                if envelope != Envelope::Delta && deltas > 1 {
                    bail!(
                        "non-delta endpoint {} response layout declares {deltas} delta fields (at most one allowed)",
                        e.path
                    );
                }
                Some(fields)
            }
        };
        let handler = match &e.handler {
            None => None,
            Some(name) => {
                if !is_handler_name(name) {
                    bail!("handler name must be kebab-case ascii: {name}");
                }
                Some(name.clone())
            }
        };
        let client_surface = match e.surface.as_deref() {
            None | Some("client") => true,
            Some("generic") => false,
            Some(other) => bail!("endpoint {} has unsupported surface class: {other}", e.path),
        };
        let type_source = match e.type_source.as_deref() {
            None | Some("client") => "client".to_string(),
            Some("internal") => "internal".to_string(),
            Some(other) => bail!("endpoint {} has unsupported type source: {other}", e.path),
        };
        if !matches!(e.status, 200 | 202) {
            bail!(
                "endpoint {} declares unsupported success status {} (only 200/202 supported)",
                e.path,
                e.status
            );
        }
        if e.state != "implemented" && e.status != 200 {
            bail!(
                "planned endpoint {} must not declare a non-200 success status ({})",
                e.path,
                e.status
            );
        }
        rows.push(Row {
            service: normalize_service(&e.service),
            path: e.path.clone(),
            method,
            request: e.request.clone(),
            response: e.response.clone(),
            envelope,
            priority: e.priority,
            status: e.status,
            implemented: e.state == "implemented",
            source: e.source.clone(),
            body,
            response_layout,
            handler,
            auth: e.auth,
            client_surface,
            type_source,
        });
    }
    for row in &rows {
        if row.implemented && row.handler.is_none() {
            bail!("implemented endpoint {} needs a handler", row.path);
        }
        if !row.implemented && row.handler.is_some() {
            bail!("planned endpoint {} must not declare a handler", row.path);
        }
    }
    rows.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then(a.method.cmp(&b.method))
            .then(a.service.cmp(&b.service))
    });
    Ok(rows)
}

/// 校验错误响应清单：标识唯一、状态码 4xx/5xx、body 是 JSON 对象（或含一个 `{msg}` 的模板），
/// 线上 `code` 字段必须与 wire_code 一致（缺省等于生成标识）。
fn build_errors(file: &ErrorsFile) -> Result<Vec<ErrorRow>> {
    let mut out = Vec::with_capacity(file.errors.len());
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for def in &file.errors {
        if !is_service_code_name(&def.code) {
            bail!("error code must be UPPER_SNAKE ascii: {}", def.code);
        }
        if !seen.insert(def.code.clone()) {
            bail!("duplicate error code: {}", def.code);
        }
        if !(400..=599).contains(&def.status) {
            bail!(
                "error {} has a non-error HTTP status {}",
                def.code,
                def.status
            );
        }
        if def.body.trim().is_empty() {
            bail!("error {} has an empty body", def.code);
        }
        let wire_code = if def.wire_code.is_empty() {
            def.code.clone()
        } else {
            def.wire_code.clone()
        };
        if !is_service_code_name(&wire_code) {
            bail!(
                "error {} wire_code must be UPPER_SNAKE ascii: {}",
                def.code,
                wire_code
            );
        }
        let placeholders = def.body.matches("{msg}").count();
        let template = match placeholders {
            0 => None,
            1 => Some(def.body.clone()),
            other => bail!(
                "error {} body has {} {{msg}} placeholders (at most 1)",
                def.code,
                other
            ),
        };
        let filled = template
            .clone()
            .unwrap_or_else(|| def.body.clone())
            .replace("{msg}", "x");
        let parsed: serde_json::Value = serde_json::from_str(&filled)
            .with_context(|| format!("error {} body is not JSON: {}", def.code, def.body))?;
        let Some(object) = parsed.as_object() else {
            bail!("error {} body must be a JSON object", def.code);
        };
        if !object.contains_key("msg") {
            bail!("error {} body must carry a msg field", def.code);
        }
        match object.get("code").and_then(|value| value.as_str()) {
            Some(code) if code == wire_code => {}
            Some(code) => bail!(
                "error {} body declares code {code}, expected {wire_code}",
                def.code
            ),
            None => {}
        }
        if template.is_none() && wire_code != def.code {
            bail!(
                "error {} declares wire_code {} but its static body carries no code",
                def.code,
                wire_code
            );
        }
        out.push(ErrorRow {
            code: def.code.clone(),
            status: def.status,
            body: def.body.clone(),
            wire_code,
            template,
            note: def.note.clone(),
        });
    }
    Ok(out)
}

/// 校验业务 result 清单：标识唯一、body 是 JSON 对象且 `result` 字段等于声明值。
fn build_results(file: &ResultsFile) -> Result<Vec<ResultDefJson>> {
    let mut out = Vec::with_capacity(file.results.len());
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for def in &file.results {
        if !is_service_code_name(&def.code) {
            bail!("result code must be UPPER_SNAKE ascii: {}", def.code);
        }
        if !seen.insert(def.code.clone()) {
            bail!("duplicate result code: {}", def.code);
        }
        if !(0..=999).contains(&def.result) {
            bail!(
                "result {} has an out-of-range value {}",
                def.code,
                def.result
            );
        }
        if def.note.trim() != def.note {
            bail!("result {} note has stray whitespace", def.code);
        }
        let parsed: serde_json::Value = serde_json::from_str(&def.body)
            .with_context(|| format!("result {} body is not JSON: {}", def.code, def.body))?;
        let Some(object) = parsed.as_object() else {
            bail!("result {} body must be a JSON object", def.code);
        };
        match object.get("result").and_then(|value| value.as_i64()) {
            Some(value) if value == def.result => {}
            other => bail!("result {} body declares result {:?}", def.code, other),
        }
        out.push(def.clone());
    }
    Ok(out)
}

fn normalize_surface_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{}", trimmed.trim_start_matches('/'))
    }
}

fn is_service_code_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// 校验客户端服务码面，并标注每个码是否已被端点表覆盖。
fn build_surface(surface: &SurfaceFile, rows: &[Row]) -> Result<Vec<SurfaceRow>> {
    if surface.codes.is_empty() {
        bail!("service-code manifest has no codes");
    }
    let implemented_paths: BTreeSet<&str> = rows
        .iter()
        .filter(|row| row.implemented)
        .map(|row| row.path.as_str())
        .collect();
    let mut out = Vec::with_capacity(surface.codes.len());
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for def in &surface.codes {
        if !is_service_code_name(&def.code) {
            bail!("service code must be UPPER_SNAKE ascii: {}", def.code);
        }
        let path = normalize_surface_path(&def.path);
        if path.len() < 2 || path.split('/').skip(1).any(|seg| seg.is_empty()) {
            bail!(
                "service code {} has malformed path {:?}",
                def.code,
                def.path
            );
        }
        if def.note.trim() != def.note {
            bail!("service code {} note has stray whitespace", def.code);
        }
        if !def.raw_path.is_empty() && normalize_surface_path(&def.raw_path) != path {
            bail!(
                "service code {} path {:?} does not match raw_path {:?} after normalization",
                def.code,
                def.path,
                def.raw_path
            );
        }
        seen.insert(path.clone());
        out.push(SurfaceRow {
            code: def.code.clone(),
            path: path.clone(),
            kind: SurfaceKind::parse(&def.match_kind)?,
            refs: def.refs,
            implemented: implemented_paths.contains(path.as_str()),
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path).then(a.code.cmp(&b.code)));
    // 双向校验：声明为 client 的端点路径必须出现在服务码面里（防止凭空发明路径）。
    for row in rows.iter().filter(|row| row.client_surface) {
        if !seen.contains(&row.path) {
            bail!(
                "endpoint {} is declared client surface but is not in the service-code manifest \
                 (add it there, or mark the endpoint \"surface\": \"generic\")",
                row.path
            );
        }
    }
    Ok(out)
}

/// 请求体字段校验（fail-closed）：body 里声明为 client 的字段必须能在客户端请求类里找到同名字段，
/// 且类型能对上客户端字段类型（string/int/List<int>/List<string>）；客户端类没有的字段必须显式标
/// source = compat（例如官方客户端空体的 batchChangeWorkChar，其它客户端仍可能带字段）。
fn check_body_fields(row: &Row, request: &TypeRefDef) -> Result<()> {
    let Some(body) = row.body.as_ref() else {
        return Ok(());
    };
    for field in &body.fields {
        if !field.client {
            continue;
        }
        let matched = request
            .fields
            .iter()
            .find(|client| field.wire.iter().any(|wire| wire == &client.name));
        let Some(client) = matched else {
            bail!(
                "body field {} ({}) in {} is not a field of client class {} (client fields: {}); \
                 mark it \"source\": \"compat\" if it is deliberate",
                field.name,
                field.wire.join("|"),
                row.path,
                request.class,
                client_field_names(request)
            );
        };
        if let Some(allowed) = allowed_field_types(&client.ty) {
            if !allowed.contains(&field.ty) {
                bail!(
                    "body field {} in {} declares {} but client class {} has {} {}",
                    field.name,
                    row.path,
                    field.ty.as_str(),
                    request.class,
                    client.ty,
                    client.name
                );
            }
        }
    }
    Ok(())
}

fn allowed_field_types(client_ty: &str) -> Option<&'static [FieldTy]> {
    const STR: &[FieldTy] = &[FieldTy::Str, FieldTy::NullableStr, FieldTy::StrOrNumber];
    const INT: &[FieldTy] = &[FieldTy::I64, FieldTy::StrOrNumber];
    const INT_LIST: &[FieldTy] = &[FieldTy::I64List];
    const STR_LIST: &[FieldTy] = &[FieldTy::StringList];
    match client_ty.trim() {
        "string" => Some(STR),
        "int" | "long" | "short" | "byte" | "uint" | "ulong" => Some(INT),
        "List<int>" | "List<long>" | "List<short>" => Some(INT_LIST),
        "List<string>" => Some(STR_LIST),
        _ => None,
    }
}

fn client_field_names(request: &TypeRefDef) -> String {
    let names: Vec<&str> = request
        .fields
        .iter()
        .take(12)
        .map(|field| field.name.as_str())
        .collect();
    if names.is_empty() {
        "(none)".to_string()
    } else {
        names.join(", ")
    }
}

/// 响应体布局校验（fail-closed）：声明为 client 的字段必须在客户端响应类里存在，且种类相容。
fn check_response_layout(
    row: &Row,
    layout: &[ResponseFieldRow],
    response: &TypeRefDef,
) -> Result<()> {
    let declared: Vec<&str> = response.fields.iter().map(|f| f.name.as_str()).collect();
    // 客户端类没有析出字段（例如 syncPushMessage）时不猜，交给响应形状测试兜底。
    if declared.is_empty() {
        return Ok(());
    }
    for field in layout {
        if !field.client {
            continue;
        }
        // 布局里的 name 是 Rust 参数名（snake_case），wire 才是客户端类字段名。
        let Some(info) = response.fields.iter().find(|info| info.name == field.wire) else {
            bail!(
                "response layout field {} (wire {}) for {} is not a field of client class {} (client fields: {:?})",
                field.name,
                field.wire,
                row.path,
                response.class,
                declared
            );
        };
        match field.kind {
            RespKind::I64 => {
                if !matches!(
                    info.ty.as_str(),
                    "long" | "int" | "short" | "sbyte" | "byte" | "uint" | "ulong" | "ushort"
                        // 这些客户端枚举没有 StringEnumConverter，线形为整数。
                        | "GachaDetailData.GachaObjGroupType"
                        | "Act24SideEatResponse.EndingAction"
                ) {
                    bail!(
                        "response field {} in {} declares i64 but client class field type is {}",
                        field.name,
                        row.path,
                        info.ty
                    );
                }
            }
            RespKind::Bool => {
                if info.ty != "bool" {
                    bail!(
                        "response field {} in {} declares bool but client class field type is {}",
                        field.name,
                        row.path,
                        info.ty
                    );
                }
            }
            RespKind::Delta => {
                if !info.ty.contains("PlayerDataDelta") {
                    bail!(
                        "response field {} in {} declares delta but client class field type is {}",
                        field.name,
                        row.path,
                        info.ty
                    );
                }
            }
            RespKind::Json | RespKind::OptionalJson => {}
        }
    }
    Ok(())
}

/// 类型名校验（fail-closed）：声明为 client 的端点，其 request/response 类名与响应 envelope
/// 必须与客户端类型映射一致；服务端自有类型必须显式标 type_source = internal。
fn validate_types(rows: &[Row], type_map: &TypeMapFile) -> Result<()> {
    let lookup: BTreeMap<&str, &TypeMapEntry> = type_map
        .mappings
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    for row in rows {
        if row.type_source == "internal" {
            continue;
        }
        if !row.client_surface {
            bail!(
                "endpoint {} is generic surface but keeps client types (set \"type_source\": \"internal\")",
                row.path
            );
        }
        let Some(entry) = lookup.get(row.path.as_str()) else {
            bail!(
                "endpoint {} has no client type mapping (run scripts/type-map.ps1, or mark \"type_source\": \"internal\")",
                row.path
            );
        };
        let Some(response) = entry.response.as_ref() else {
            bail!(
                "client type map has no response class for {} (mark \"type_source\": \"internal\" if it is not a client contract)",
                row.path
            );
        };
        if response.class != row.response {
            bail!(
                "endpoint {} declares response {} but the client contract is {} ({})",
                row.path,
                row.response,
                response.class,
                response.confidence
            );
        }
        if let Some(declared) = row.request.as_ref() {
            match entry.request.as_ref() {
                Some(request) if &request.class == declared => {
                    check_body_fields(row, request)?;
                }
                Some(request) => bail!(
                    "endpoint {} declares request {} but the client contract is {} ({})",
                    row.path,
                    declared,
                    request.class,
                    request.confidence
                ),
                None => bail!(
                    "endpoint {} declares request {} but the client contract has no request class",
                    row.path,
                    declared
                ),
            }
        }
        if entry.envelope != row.envelope.as_str() {
            bail!(
                "endpoint {} declares envelope {} but client response {} implies {}",
                row.path,
                row.envelope.as_str(),
                response.class,
                entry.envelope
            );
        }
        if row.envelope == Envelope::Delta {
            let declared: Vec<&str> = response.fields.iter().map(|f| f.name.as_str()).collect();
            if !declared.iter().any(|name| *name == "playerDataDelta") {
                bail!(
                    "delta endpoint {} response class {} does not declare playerDataDelta (client fields: {:?})",
                    row.path,
                    response.class,
                    declared
                );
            }
        }
        if let Some(layout) = &row.response_layout {
            check_response_layout(row, layout, response)?;
        }
    }
    Ok(())
}

fn unique_path_count(surface: &[SurfaceRow]) -> usize {
    surface
        .iter()
        .map(|row| row.path.as_str())
        .collect::<BTreeSet<_>>()
        .len()
}

fn alias_paths(surface: &[SurfaceRow]) -> Vec<&str> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    surface
        .iter()
        .filter(|row| !seen.insert(row.path.as_str()))
        .map(|row| row.path.as_str())
        .collect()
}

fn print_report(
    surface: &[SurfaceRow],
    rows: &[Row],
    file: &SurfaceFile,
    type_map: &TypeMapFile,
) -> Result<()> {
    let covered = surface.iter().filter(|code| code.implemented).count();
    let implemented = rows.iter().filter(|row| row.implemented).count();
    println!("contract-gen surface report (schema v{})", file.version);
    println!("  source: {}", file.source);
    println!(
        "  service codes: {} rows / {} unique paths / {} aliases: {}",
        surface.len(),
        unique_path_count(surface),
        alias_paths(surface).len(),
        alias_paths(surface).join(", ")
    );
    println!(
        "  endpoints: {} declared / {} implemented",
        rows.len(),
        implemented
    );
    println!("  covered service codes: {covered}");
    println!(
        "  type map: {} paths / {} request+response / {} unmatched / ground truth {}/{} bind pairs (source: {})",
        type_map.mappings.len(),
        type_map.stats.both,
        type_map.stats.unmatched,
        type_map.stats.bind_hits,
        type_map.stats.bind_pairs,
        type_map.source
    );
    println!();
    let mut domains: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for code in surface {
        let domain = code
            .path
            .trim_start_matches('/')
            .split('/')
            .next()
            .unwrap_or("");
        let entry = domains.entry(domain).or_insert((0, 0));
        entry.0 += 1;
        if code.implemented {
            entry.1 += 1;
        }
    }
    println!(
        "  {:<14} {:>6} {:>6} {:>4}",
        "domain", "codes", "done", "pct"
    );
    for (domain, (total, done)) in &domains {
        let pct = if *total == 0 { 0 } else { done * 100 / total };
        println!("  {:<14} {:>6} {:>6} {:>3}%", domain, total, done, pct);
    }
    println!();
    println!(
        "  hint: mark an endpoint \"surface\": \"generic\" when it is not a client ServiceCode."
    );
    Ok(())
}

fn render(
    manifest: &Manifest,
    surface: &[SurfaceRow],
    surface_version: u32,
    type_map: &TypeMapFile,
    errors: &[ErrorRow],
    errors_version: u32,
    results: &[ResultDefJson],
    results_version: u32,
) -> Result<String> {
    let rows = build_rows(manifest)?;
    let mut out = String::new();
    out.push_str("//! @generated by contract-gen from contracts/endpoints.json and contracts/service-codes.json; DO NOT EDIT.\n");
    out.push_str(&format!(
        "//! manifest schema_version = {}\n",
        manifest.version
    ));
    out.push_str(&format!(
        "//! service-code manifest schema_version = {}\n",
        surface_version
    ));
    out.push_str(&format!(
        "//! type-map schema_version = {} ({} paths, {} request+response, {} bind pairs, {} bind hits)\n",
        type_map.version,
        type_map.mappings.len(),
        type_map.stats.both,
        type_map.stats.bind_pairs,
        type_map.stats.bind_hits
    ));
    out.push_str(&format!("//! type-map source: {}\n", type_map.source));
    out.push_str(&format!(
        "//! errors manifest schema_version = {}\n",
        errors_version
    ));
    out.push_str(&format!(
        "//! results manifest schema_version = {} ({} business results)\n",
        results_version,
        results.len()
    ));
    out.push_str(&format!(
        "//! client scan: {} files / {} classes / {} paths unmatched\n",
        type_map.stats.files, type_map.stats.classes, type_map.stats.unmatched
    ));
    out.push_str("\n");
    out.push_str("#[cfg(feature = \"routes\")]\nmod routes {\n");
    out.push_str("#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]\n");
    out.push_str("pub enum Method {\n    Get,\n    Post,\n}\n\n");
    out.push_str("impl Method {\n");
    out.push_str("    pub fn as_str(self) -> &'static str {\n");
    out.push_str("        match self {\n            Method::Get => \"GET\",\n            Method::Post => \"POST\",\n        }\n");
    out.push_str("    }\n}\n\n");
    out.push_str("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n");
    out.push_str("pub enum EnvelopeKind {\n    Plain,\n    Delta,\n    Init,\n}\n\n");
    let mut handlers: Vec<(String, String)> = Vec::new();
    for row in &rows {
        if let Some(name) = &row.handler {
            let variant = handler_variant(name);
            if !handlers.iter().any(|(k, _)| k == name) {
                handlers.push((name.clone(), variant));
            }
        }
    }
    out.push_str("/// 业务 handler 标识：由 manifest 的 handler 字段生成，dtnext-net 按它分发。\n");
    out.push_str("#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]\n");
    out.push_str("pub enum Handler {\n");
    for (name, variant) in &handlers {
        out.push_str(&format!("    /// `{name}`\n    {variant},\n"));
    }
    out.push_str("}\n\n");
    out.push_str("#[derive(Debug)]\n");
    out.push_str("pub struct Endpoint {\n");
    out.push_str("    pub service: &'static str,\n");
    out.push_str("    pub path: &'static str,\n");
    out.push_str("    pub method: Method,\n");
    out.push_str("    pub request: Option<&'static str>,\n");
    out.push_str("    pub response: &'static str,\n");
    out.push_str("    pub envelope: EnvelopeKind,\n");
    out.push_str("    pub priority: u8,\n");
    out.push_str("    /// 成功响应的 HTTP 状态码（200 普通端点 / 202 building 批量端点）。\n");
    out.push_str("    pub status: u16,\n");
    out.push_str("    pub implemented: bool,\n");
    out.push_str("    pub source: &'static str,\n");
    out.push_str("    pub handler: Option<Handler>,\n");
    out.push_str("    /// 是否需要 uid/secret 鉴权。\n");
    out.push_str("    pub auth: bool,\n");
    out.push_str(
        "    /// 该路径是否必须出现在客户端 ServiceCode 面（server_time 这类为 false）。\n",
    );
    out.push_str("    pub client_surface: bool,\n");
    out.push_str(
        "    /// 类型名是否必须是客户端契约类（server_time/syncPushMessage 为 false）。\n",
    );
    out.push_str("    pub client_types: bool,\n");
    out.push_str("}\n\n");
    out.push_str(&format!(
        "pub const ENDPOINT_COUNT: usize = {};\n\n",
        rows.len()
    ));
    out.push_str("pub static ENDPOINTS: &[Endpoint] = &[\n");
    for r in &rows {
        let req = match &r.request {
            Some(s) => format!("Some({s:?})"),
            None => "None".to_string(),
        };
        let handler = match &r.handler {
            Some(name) => format!("Some(Handler::{})", handler_variant(name)),
            None => "None".to_string(),
        };
        out.push_str(&format!(
            "    Endpoint {{ service: {:?}, path: {:?}, method: {}, request: {}, response: {:?}, envelope: {}, priority: {}, status: {}, implemented: {}, source: {:?}, handler: {}, auth: {}, client_surface: {}, client_types: {} }},\n",
            r.service, r.path, r.method.rust(), req, r.response, r.envelope.rust(), r.priority, r.status, r.implemented, r.source, handler, r.auth, r.client_surface, r.type_source == "client"
        ));
    }
    out.push_str("];\n\n");
    out.push_str("/// 全部端点。\n");
    out.push_str("pub fn all() -> &'static [Endpoint] {\n    ENDPOINTS\n}\n\n");
    out.push_str("/// 按路径精确查找（ENDPOINTS 按 path 排序，二分）。\n");
    out.push_str("pub fn find_by_path(path: &str) -> Option<&'static Endpoint> {\n");
    out.push_str("    ENDPOINTS\n        .binary_search_by(|e| e.path.cmp(path))\n        .ok()\n        .map(|i| &ENDPOINTS[i])\n");
    out.push_str("}\n\n");
    out.push_str("/// 按 method + path 精确查找（同路径的 GET/POST 端点靠 method 区分；线性扫描，端点表很小）。\n");
    out.push_str(
        "pub fn find_endpoint(method: Method, path: &str) -> Option<&'static Endpoint> {\n",
    );
    out.push_str("    ENDPOINTS.iter().find(|e| e.method == method && e.path == path)\n");
    out.push_str("}\n\n");
    out.push_str("/// 按服务码查找（允许 service 不带前导 /）。\n");
    out.push_str("pub fn find_by_service(service: &str) -> Option<&'static Endpoint> {\n");
    out.push_str("    let normalized = if service.starts_with('/') { service.to_string() } else { format!(\"/{}\", service) };\n");
    out.push_str("    ENDPOINTS.iter().find(|e| e.service == normalized)\n");
    out.push_str("}\n\n");
    out.push_str("/// 已实现端点（M0 用于状态页/验收）。\n");
    out.push_str("pub fn implemented() -> impl Iterator<Item = &'static Endpoint> {\n    ENDPOINTS.iter().filter(|e| e.implemented)\n}\n");
    out.push_str("}\n\n#[cfg(feature = \"routes\")]\npub use routes::*;\n");
    render_surface(surface, &mut out);
    render_types(type_map, &mut out);
    render_errors(errors, &mut out);
    render_results(results, &mut out);
    render_requests(&rows, &mut out)?;
    render_responses(&rows, &mut out)?;
    Ok(out)
}

/// 生成 types 模块：客户端路径 -> 请求/响应类 + 由响应基类推出的 envelope。
fn render_fields(reference: Option<&TypeRefDef>) -> String {
    let Some(reference) = reference else {
        return "[]".to_string();
    };
    let mut out = String::from("[");
    for field in &reference.fields {
        out.push_str(&format!(
            "FieldSpec {{ name: {:?}, ty: {:?} }}, ",
            field.name, field.ty
        ));
    }
    out.push(']');
    out
}

fn render_types(type_map: &TypeMapFile, out: &mut String) {
    out.push_str("\n/// 客户端路径 -> 请求/响应类映射（contracts/type-map.json 生成）。\n");
    out.push_str("#[cfg(feature = \"catalog\")]\npub mod types {\n");
    out.push_str("    use crate::EnvelopeKind;\n\n");
    out.push_str("    #[derive(Debug)]\n");
    out.push_str("    pub struct FieldSpec {\n        pub name: &'static str,\n        pub ty: &'static str,\n    }\n\n");
    out.push_str("    #[derive(Debug)]\n");
    out.push_str("    pub struct TypeMapping {\n");
    out.push_str("        pub path: &'static str,\n        pub request: Option<&'static str>,\n");
    out.push_str("        pub response: Option<&'static str>,\n        pub response_base: Option<&'static str>,\n");
    out.push_str("        pub envelope: EnvelopeKind,\n        pub confidence: &'static str,\n");
    out.push_str("        pub request_fields: &'static [FieldSpec],\n        pub response_fields: &'static [FieldSpec],\n    }\n\n");
    out.push_str(&format!(
        "    pub const MAPPING_COUNT: usize = {};\n\n",
        type_map.mappings.len()
    ));
    out.push_str("    pub static MAPPINGS: &[TypeMapping] = &[\n");
    for entry in &type_map.mappings {
        let envelope = match entry.envelope.as_str() {
            "delta" => "EnvelopeKind::Delta",
            "init" => "EnvelopeKind::Init",
            _ => "EnvelopeKind::Plain",
        };
        let request = match entry.request.as_ref() {
            Some(reference) => format!("Some({:?})", reference.class),
            None => "None".to_string(),
        };
        let response = match entry.response.as_ref() {
            Some(reference) => format!("Some({:?})", reference.class),
            None => "None".to_string(),
        };
        let response_base = entry
            .response
            .as_ref()
            .and_then(|reference| reference.base.as_ref())
            .map(|base| format!("Some({base:?})"))
            .unwrap_or_else(|| "None".to_string());
        let confidence = entry
            .response
            .as_ref()
            .or(entry.request.as_ref())
            .map(|reference| reference.confidence.as_str())
            .unwrap_or("");
        let request_fields = render_fields(entry.request.as_ref());
        let response_fields = render_fields(entry.response.as_ref());
        out.push_str(&format!(
            "        TypeMapping {{ path: {:?}, request: {}, response: {}, response_base: {}, envelope: {}, confidence: {:?}, request_fields: &{}, response_fields: &{} }},\n",
            entry.path, request, response, response_base, envelope, confidence, request_fields, response_fields
        ));
    }
    out.push_str("    ];\n\n");
    out.push_str("    /// 按路径精确查找（MAPPINGS 按 path 排序）。\n");
    out.push_str("    pub fn find(path: &str) -> Option<&'static TypeMapping> {\n");
    out.push_str("        MAPPINGS.iter().find(|mapping| mapping.path == path)\n    }\n}\n");
}

/// 生成 surface 模块：客户端全量 ServiceCode 与覆盖标记。
/// 生成 errors 模块：统一错误响应（静态 body / 动态模板），dtnext-net 与 dtnext-shard 直接引用。
fn render_errors(errors: &[ErrorRow], out: &mut String) {
    out.push_str("/// 统一错误响应：由 contracts/errors.json 生成（静态 body 与旧实现逐字节一致；template 定义用 body_with_msg 填动态文案）。\n");
    out.push_str("pub mod errors {\n");
    out.push_str("    /// 一条错误响应定义。\n");
    out.push_str("    #[derive(Debug, Clone, Copy, PartialEq, Eq)]\n");
    out.push_str("    pub struct ErrorDef {\n        pub code: &'static str,\n        pub status: u16,\n        /// 线上响应体里的 code 字段值（模板定义可能与 code 不同）。\n        pub wire_code: &'static str,\n        /// 静态响应体；模板定义里是含 {msg} 的模板文本。\n        pub body: &'static str,\n        /// 含 {msg} 的动态模板（None = 静态 body）。\n        pub template: Option<&'static str>,\n    }\n\n");
    for def in errors {
        let note = if def.note.is_empty() {
            def.code.as_str()
        } else {
            def.note.as_str()
        };
        out.push_str(&format!("    /// {note}\n"));
        let template = match &def.template {
            Some(template) => format!("Some({template:?})"),
            None => "None".to_string(),
        };
        out.push_str(&format!(
            "    pub const {}: ErrorDef = ErrorDef {{ code: {:?}, status: {}, wire_code: {:?}, body: {:?}, template: {} }};\n\n",
            def.code, def.code, def.status, def.wire_code, def.body, template
        ));
    }
    out.push_str("    /// 全部错误定义。\n");
    out.push_str("    pub const ALL: &[ErrorDef] = &[");
    let names: Vec<&str> = errors.iter().map(|def| def.code.as_str()).collect();
    out.push_str(&names.join(", "));
    out.push_str("];\n\n");
    out.push_str("    /// 按错误码查找（生成标识，不是线上 wire_code）。\n    pub fn find(code: &str) -> Option<&'static ErrorDef> {\n        ALL.iter().find(|def| def.code == code)\n    }\n\n");
    out.push_str("    /// 静态响应体字节；模板定义返回模板本身（用 body_with_msg 填充）。\n");
    out.push_str("    pub fn body_bytes(def: ErrorDef) -> &'static [u8] {\n        def.body.as_bytes()\n    }\n\n");
    out.push_str(
        "    /// 动态错误响应体：模板里的 {msg} 会被 JSON 转义后的文案替换；静态定义忽略 msg。\n",
    );
    out.push_str("    pub fn body_with_msg(def: ErrorDef, msg: &str) -> Vec<u8> {\n        match def.template {\n            Some(template) => crate::encode::fill_template(template, msg),\n            None => def.body.as_bytes().to_vec(),\n        }\n    }\n");
    out.push_str("}\n\n");
}

/// 生成 results 模块：业务 result 码（HTTP 200 + 固定 `{"result":N}` 响应体）。
fn render_results(results: &[ResultDefJson], out: &mut String) {
    out.push_str("/// 业务 result 码：由 contracts/results.json 生成（HTTP 200 + 固定响应体，客户端按 result 分支）。\n");
    out.push_str("pub mod results {\n");
    out.push_str("    /// 一条业务 result 定义（body 与参考实现逐字节一致）。\n");
    out.push_str("    #[derive(Debug, Clone, Copy, PartialEq, Eq)]\n");
    out.push_str("    pub struct ResultDef {\n        pub code: &'static str,\n        pub result: i64,\n        pub body: &'static str,\n    }\n\n");
    for def in results {
        let note = if def.note.is_empty() {
            def.code.as_str()
        } else {
            def.note.as_str()
        };
        out.push_str(&format!("    /// {note}\n"));
        out.push_str(&format!(
            "    pub const {}: ResultDef = ResultDef {{ code: {:?}, result: {}, body: {:?} }};\n\n",
            def.code, def.code, def.result, def.body
        ));
    }
    out.push_str("    /// 全部业务 result 定义。\n    pub const ALL: &[ResultDef] = &[");
    let names: Vec<&str> = results.iter().map(|def| def.code.as_str()).collect();
    out.push_str(&names.join(", "));
    out.push_str("];\n\n");
    out.push_str("    /// 按业务 result 码查找。\n    pub fn find(code: &str) -> Option<&'static ResultDef> {\n        ALL.iter().find(|def| def.code == code)\n    }\n\n");
    out.push_str("    /// 响应体字节（HTTP 200 直接写回）。\n    pub fn body_bytes(def: ResultDef) -> &'static [u8] {\n        def.body.as_bytes()\n    }\n");
    out.push_str("}\n\n");
}

fn render_surface(surface: &[SurfaceRow], out: &mut String) {
    out.push_str("\n/// 客户端 ServiceCode 面（contracts/service-codes.json 生成）：全量服务码与覆盖情况。\n");
    out.push_str("/// implemented 表示该路径已被端点表实现（不是 planned）。\n");
    out.push_str("#[cfg(feature = \"catalog\")]\npub mod surface {\n");
    out.push_str("    /// 客户端常量与路径的对应方式。\n");
    out.push_str("    #[derive(Debug, Clone, Copy, PartialEq, Eq)]\n");
    out.push_str("    pub enum MatchKind {\n        Exact,\n        Segment,\n        Loose,\n        Missing,\n    }\n\n");
    out.push_str("    #[derive(Debug)]\n");
    out.push_str("    pub struct ServiceCode {\n");
    out.push_str("        pub code: &'static str,\n        pub path: &'static str,\n        pub kind: MatchKind,\n");
    out.push_str("        pub refs: u32,\n        pub implemented: bool,\n    }\n\n");
    out.push_str(&format!(
        "    pub const CODE_COUNT: usize = {};\n\n",
        surface.len()
    ));
    out.push_str("    pub static ALL: &[ServiceCode] = &[\n");
    for row in surface {
        out.push_str(&format!(
            "        ServiceCode {{ code: {:?}, path: {:?}, kind: {}, refs: {}, implemented: {} }},\n",
            row.code,
            row.path,
            row.kind.rust(),
            row.refs,
            row.implemented
        ));
    }
    out.push_str("    ];\n\n");
    out.push_str("    /// 按路径精确查找（ALL 按 path 排序；同路径别名取第一行）。\n");
    out.push_str("    pub fn find(path: &str) -> Option<&'static ServiceCode> {\n");
    out.push_str("        ALL.iter().find(|code| code.path == path)\n    }\n\n");
    out.push_str("    /// 首段域（例如 /building/sync 的域是 building）。\n");
    out.push_str("    pub fn domain(path: &str) -> &str {\n");
    out.push_str("        path.trim_start_matches('/').split('/').next().unwrap_or(\"\")\n    }\n");
    out.push_str("}\n");
}

/// 生成 request 模块：每个带 body 描述的端点一个请求 struct + parse。
/// 生成 parse 里的一次字段提取；带值域约束时套上运行时校验函数（违反 → BodyError::OutOfRange/BadLength → 400）。
fn render_field_expr(field: &FieldRow, aliases: &str) -> String {
    let raw = format!(
        "body.{}(&[{}])?",
        field.ty.accessor(field.required),
        aliases
    );
    let Some(check) = &field.check else {
        return raw;
    };
    let field_name = format!("{:?}", field.wire[0]);
    match field.ty {
        FieldTy::I64 => {
            let bound = |value: Option<i64>| match value {
                Some(value) => format!("Some({value}i64)"),
                None => "None".to_string(),
            };
            let func = if field.required {
                "require_i64_in"
            } else {
                "require_i64_in_opt"
            };
            format!(
                "crate::body::{func}({field_name}, {raw}, {}, {})?",
                bound(check.min),
                bound(check.max)
            )
        }
        FieldTy::Str | FieldTy::NullableStr => {
            let non_empty = check.non_empty.unwrap_or(false);
            let len_max = match check.len_max {
                Some(limit) => format!("Some({limit}usize)"),
                None => "None".to_string(),
            };
            let func = if field.required {
                "require_string"
            } else {
                "require_string_opt"
            };
            format!("crate::body::{func}({field_name}, {raw}, {non_empty}, {len_max})?")
        }
        _ => raw,
    }
}

fn render_requests(rows: &[Row], out: &mut String) -> Result<()> {
    let bodied: Vec<(&Row, &BodyRow)> = rows
        .iter()
        .filter_map(|row| row.body.as_ref().map(|body| (row, body)))
        .collect();
    if bodied.is_empty() {
        return Ok(());
    }
    let mut seen: BTreeMap<&str, &BodyRow> = BTreeMap::new();
    out.push_str("\n/// 请求体类型与解析：字段别名、缺省语义、类型校验都由这里生成。\n");
    out.push_str("pub mod request {\n");
    out.push_str("    use crate::body::{Body, BodyError, BodyMode};\n");
    for (row, body) in &bodied {
        let name = row
            .request
            .as_deref()
            .context("body without request type")?;
        if let Some(previous) = seen.insert(name, body) {
            if previous != *body {
                bail!("conflicting request type in body declarations: {name}");
            }
            continue;
        }
        out.push_str(&format!(
            "\n    /// {} 的请求体（{}；body mode {}）。\n",
            row.path,
            name,
            body.mode.as_str()
        ));
        out.push_str("    #[derive(Debug, Clone, Default, PartialEq)]\n");
        out.push_str(&format!("    pub struct {name} {{\n"));
        for field in &body.fields {
            out.push_str(&format!(
                "        pub {}: {},\n",
                field.name,
                field.ty.rust_type(!field.required)
            ));
        }
        out.push_str("    }\n\n");
        out.push_str(&format!("    impl {name} {{\n"));
        out.push_str(&format!(
            "        pub const BODY_MODE: BodyMode = {};\n\n",
            body.mode.rust()
        ));
        out.push_str("        pub fn parse(bytes: &[u8]) -> Result<Self, BodyError> {\n");
        if body.fields.is_empty() {
            // 只有校验没有字段：仍然解析一次（body mode 决定什么算合法请求体）。
            out.push_str("            let _body = Body::parse(bytes, Self::BODY_MODE)?;\n");
            out.push_str("            Ok(Self::default())\n");
        } else {
            out.push_str("            let body = Body::parse(bytes, Self::BODY_MODE)?;\n");
            out.push_str("            Ok(Self {\n");
            for field in &body.fields {
                let aliases = field
                    .wire
                    .iter()
                    .map(|w| format!("{w:?}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!(
                    "                {}: {},\n",
                    field.name,
                    render_field_expr(field, &aliases)
                ));
            }
            out.push_str("            })\n");
        }
        out.push_str("        }\n");
        out.push_str("    }\n");
    }
    out.push_str("}\n");
    Ok(())
}

/// 生成 response 模块：每个声明了 response_layout 的端点得到一个
/// `<handler>_body(...) -> Vec<u8>` 编码函数（字段顺序与种类来自契约）。
fn render_responses(rows: &[Row], out: &mut String) -> Result<()> {
    let laid_out: Vec<(&Row, &Vec<ResponseFieldRow>)> = rows
        .iter()
        .filter_map(|row| row.response_layout.as_ref().map(|layout| (row, layout)))
        .collect();
    if laid_out.is_empty() {
        return Ok(());
    }
    out.push_str("\n/// 响应体编码：字段顺序/种类来自契约，花括号与逗号由运行时统一拼。\n");
    out.push_str("pub mod response {\n");
    out.push_str("    use crate::encode::{body, Part};\n");
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (row, layout) in &laid_out {
        let handler = row
            .handler
            .as_deref()
            .context("response layout on endpoint without handler")?;
        let func = format!("{}_body", handler.replace('-', "_"));
        if !seen.insert(func.clone()) {
            bail!("duplicate generated response function: {func}");
        }
        out.push_str(&format!(
            "\n    /// {} 的响应体（成功状态 {}）。\n",
            row.path, row.status
        ));
        let params: Vec<String> = layout
            .iter()
            .map(|field| {
                let param = if field.kind == RespKind::Delta {
                    "delta".to_string()
                } else {
                    field.name.clone()
                };
                format!("{param}: {}", field.kind.rust_type())
            })
            .collect();
        out.push_str(&format!(
            "    pub fn {func}({}) -> Vec<u8> {{\n",
            params.join(", ")
        ));
        out.push_str("        body(&[\n");
        for field in *layout {
            let param = if field.kind == RespKind::Delta {
                "delta".to_string()
            } else {
                field.name.clone()
            };
            let part = format!("{}({param})", field.kind.part());
            out.push_str(&format!("            ({:?}, {}),\n", field.wire, part));
        }
        out.push_str("        ])\n");
        out.push_str("    }\n");
    }
    out.push_str(&format!(
        "\n    /// 生成的响应体编码函数数量。\n    pub const RESPONSE_COUNT: usize = {};\n",
        laid_out.len()
    ));
    out.push_str("}\n");
    Ok(())
}

fn main() -> Result<()> {
    let args = Args::parse();
    let text = std::fs::read_to_string(&args.manifest)
        .with_context(|| format!("read manifest {}", args.manifest.display()))?;
    let manifest: Manifest = serde_json::from_str(&text).context("parse manifest json")?;
    let rows = build_rows(&manifest)?;
    let surface_text = std::fs::read_to_string(&args.surface)
        .with_context(|| format!("read service-code manifest {}", args.surface.display()))?;
    let surface_file: SurfaceFile =
        serde_json::from_str(&surface_text).context("parse service-code manifest json")?;
    let surface = build_surface(&surface_file, &rows)?;
    let type_map_text = std::fs::read_to_string(&args.type_map)
        .with_context(|| format!("read type map {}", args.type_map.display()))?;
    let type_map: TypeMapFile =
        serde_json::from_str(&type_map_text).context("parse type map json")?;
    validate_types(&rows, &type_map)?;
    let errors_text = std::fs::read_to_string(&args.errors)
        .with_context(|| format!("read errors manifest {}", args.errors.display()))?;
    let errors_file: ErrorsFile =
        serde_json::from_str(&errors_text).context("parse errors manifest json")?;
    let errors = build_errors(&errors_file)?;
    let results_text = std::fs::read_to_string(&args.results)
        .with_context(|| format!("read results manifest {}", args.results.display()))?;
    let results_file: ResultsFile =
        serde_json::from_str(&results_text).context("parse results manifest json")?;
    let results = build_results(&results_file)?;

    if args.report {
        return print_report(&surface, &rows, &surface_file, &type_map);
    }

    let rendered = render(
        &manifest,
        &surface,
        surface_file.version,
        &type_map,
        &errors,
        errors_file.version,
        &results,
        results_file.version,
    )?;

    if args.check {
        let existing = std::fs::read_to_string(&args.out).unwrap_or_default();
        if existing != rendered {
            bail!(
                "generated file is stale: {} (run without --check to regenerate)",
                args.out.display()
            );
        }
        println!(
            "contract-gen: up to date ({} endpoints, {} service codes, {} covered, {} type mappings, {} error definitions, {} business results)",
            manifest.endpoints.len(),
            surface.len(),
            surface.iter().filter(|code| code.implemented).count(),
            type_map.mappings.len(),
            errors.len(),
            results.len()
        );
        return Ok(());
    }

    if let Some(parent) = args.out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&args.out, &rendered)?;
    println!(
        "contract-gen: wrote {} ({} endpoints, {} service codes, {} covered, {} type mappings, {} error definitions, {} business results)",
        args.out.display(),
        manifest.endpoints.len(),
        surface.len(),
        surface.iter().filter(|code| code.implemented).count(),
        type_map.mappings.len(),
        errors.len(),
        results.len()
    );
    Ok(())
}
