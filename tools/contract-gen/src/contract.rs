include!("contract/bindings.rs");
include!("contract/audit.rs");

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;

#[derive(Deserialize)]
struct Manifest {
    version: u32,
    #[serde(default)]
    web_portal: Vec<(String, String)>,
    files: Vec<EndpointSource>,
    #[serde(default)]
    fields: FieldSets,
}

#[derive(Default, Deserialize)]
struct FieldSets {
    request: BTreeMap<String, Value>,
    response: BTreeMap<String, Value>,
}

impl FieldSets {
    fn endpoint(&self, mut row: Value) -> Result<EndpointDef> {
        for (section, definitions) in [
            ("/body/fields", &self.request),
            ("/response_fields", &self.response),
        ] {
            let Some(fields) = row.pointer_mut(section).and_then(Value::as_array_mut) else {
                continue;
            };
            for field in fields {
                if let Some(name) = field.as_str() {
                    *field = definitions.get(name)
                        .with_context(|| format!("unknown {section} field {name:?}"))?
                        .clone();
                }
            }
        }
        Ok(serde_json::from_value(row)?)
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EndpointSource {
    File(PathBuf),
    Section(EndpointSection),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EndpointSection {
    bundle: PathBuf,
    section: String,
}

pub struct Contracts {
    manifest_version: u32,
    fields: FieldSets,
    web_portal: Vec<(String, String)>,
    rows: Vec<Row>,
    declarations: Declarations,
    surface: Vec<SurfaceRow>,
    surface_version: u32,
    surface_source: String,
    type_map: TypeMapFile,
    errors: Vec<ErrorDefJson>,
    errors_version: u32,
    results: Vec<ResultDefJson>,
    results_version: u32,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Route<'a> {
    pub method: &'static str,
    pub path: &'a str,
    pub service: &'a str,
    pub handler: Option<&'a str>,
    pub implemented: bool,
    pub envelope: &'static str,
    pub request: Option<&'a str>,
    pub response: &'a str,
    pub client_surface: bool,
    #[serde(skip)]
    pub variant: Option<&'a str>,
    #[serde(skip)]
    pub file: &'a Path,
}

pub struct UpdateShape {
    pub command: String,
    pub outcome: String,
    pub update: UpdateBinding,
}

impl Contracts {
    pub fn from_directory(root: &Path) -> Result<Self> {
        let codes = root.join("response-codes.json");
        Self::load(
            &root.join("endpoints.json"),
            &root.join("service-codes.json"),
            &root.join("type-map.json"),
            &codes,
            &codes,
        )
    }

    pub fn update_shape(&self, row: Value) -> Result<UpdateShape> {
        use std::fmt::Write as _;

        let endpoint = self.fields.endpoint(row)?;
        let update = endpoint.update;
        let mut command = String::new();
        for field in endpoint.body.context("缺少请求字段")?.fields {
            if field.command.via != CommandRead::Skip {
                let name = field.command.name.as_ref().unwrap_or(&field.name);
                writeln!(command, "    pub {name}: {},", field.command_type())?;
            }
        }
        let mut outcome = String::new();
        let mut activity_id = update.force_activity.is_some();
        for field in endpoint.response_fields.context("缺少响应字段")? {
            if field.fixed.is_some() {
                continue;
            }
            let name = field.name;
            let ty = match field.kind {
                RespKind::Delta => continue,
                RespKind::Json if activity_id && name == "activity_id" => {
                    activity_id = false;
                    "String"
                }
                RespKind::Json => "serde_json::Value",
                RespKind::OptionalJson => "Option<serde_json::Value>",
                kind @ (RespKind::I64 | RespKind::Bool) => kind.parameter_type(),
            };
            writeln!(outcome, "    pub {name}: {ty},")?;
        }
        if activity_id {
            outcome.push_str("    pub activity_id: String,\n");
        }
        Ok(UpdateShape { command, outcome, update })
    }

    pub fn routes(&self) -> impl Iterator<Item = Route<'_>> {
        self.rows.iter().map(|row| Route {
            method: row.method.as_str(),
            path: &row.path,
            service: &row.service,
            handler: row.handler.as_ref().map(|handler| handler.name.as_str()),
            implemented: row.implemented,
            envelope: row.envelope.as_str(),
            request: row.request.as_deref(),
            response: &row.response,
            client_surface: row.client_surface,
            variant: row.handler.as_ref().map(|handler| handler.variant.as_str()),
            file: &row.file,
        })
    }

    pub fn load(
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
        let mut portal_routes = std::collections::BTreeSet::new();
        for (method, path) in &manifest.web_portal {
            anyhow::ensure!(matches!(method.as_str(), "GET" | "POST" | "DELETE") && path.starts_with('/') && !path.contains(['?', '#']) && portal_routes.insert((method, path)), "invalid or duplicate WebPortal route {method} {path}");
        }
        let endpoints = load_endpoints(base, &manifest)?;
        let rows = validate::build_rows(&endpoints)?;
        drop(endpoints);
        let declarations = validate::declarations(&rows)?;
        let surface_file: SurfaceFile = read_json(surface_path)?;
        let surface = validate::build_surface(surface_file.codes, &rows)?;
        let type_map = read_json(type_map_path)?;
        validate::validate_types(&rows, &type_map)?;
        let (errors_file, results_file) = load_response_codes(errors_path, results_path)?;
        validate::errors(&errors_file)?;
        validate::results(&results_file)?;
        Ok(Self {
            manifest_version: manifest.version,
            fields: manifest.fields,
            web_portal: manifest.web_portal,
            rows,
            declarations,
            surface,
            surface_version: surface_file.version,
            surface_source: surface_file.source,
            type_map,
            errors: errors_file.errors,
            errors_version: errors_file.version,
            results: results_file.results,
            results_version: results_file.version,
        })
    }

    pub fn summary(&self) -> String {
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
    arguments: Option<String>,
    update: UpdateBinding,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UpdateBinding {
    pub context: UpdateContext,
    pub receipt: bool,
    pub force_activity: Option<ForcedActivity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForcedActivity {
    pub kind: String,
    pub field: Option<String>,
    #[serde(default)]
    pub unchanged_only: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateContext {
    #[default]
    Plain,
    Uid,
    Seed,
    Battle,
    Training,
}

impl UpdateContext {
    pub fn argument(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Uid => "uid",
            Self::Seed => "seed",
            Self::Battle => "battle_id",
            Self::Training => "training_battle_id",
        }
    }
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

pub fn handler_variant(name: &str) -> String {
    name.split(['-', ':', '_'])
        .filter_map(|part| {
            let mut chars = part.chars();
            Some(chars.next()?.to_ascii_uppercase().to_string() + chars.as_str())
        })
        .collect()
}

fn load_endpoints(base: &Path, manifest: &Manifest) -> Result<Vec<EndpointDef>> {
    let mut endpoints = Vec::new();
    let mut bundles = BTreeMap::<&Path, BTreeMap<String, Vec<Value>>>::new();
    for source in &manifest.files {
        let (file, rows) = match source {
            EndpointSource::File(file) => {
                (file, read_json::<Vec<Value>>(&base.join(file))?)
            }
            EndpointSource::Section(EndpointSection { bundle, section }) => {
                let sections = match bundles.entry(bundle.as_path()) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(read_json(&base.join(bundle))?)
                    }
                };
                let rows = sections.remove(section).with_context(|| {
                    format!(
                        "unknown or duplicated endpoint section {section} in {}",
                        bundle.display()
                    )
                })?;
                (bundle, rows)
            }
        };
        let file = base.join(file);
        for row in rows {
            let path = row["path"].as_str().unwrap_or_default().to_owned();
            let location = || format!("{}: {path}", file.display());
            let mut endpoint = manifest.fields.endpoint(row).with_context(location)?;
            endpoint.file.clone_from(&file);
            endpoints.push(endpoint);
        }
    }
    for (bundle, sections) in bundles {
        if let Some(section) = sections.keys().next() {
            bail!(
                "unlisted endpoint section {section} in {}",
                bundle.display()
            );
        }
    }
    Ok(endpoints)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResponseCodes {
    errors: ErrorsFile,
    results: ResultsFile,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ErrorCodesInput {
    Bundled(ResponseCodes),
    Separate(ErrorsFile),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BusinessResultsInput {
    Bundled(ResponseCodes),
    Separate(ResultsFile),
}

fn load_response_codes(
    errors_path: &Path,
    results_path: &Path,
) -> Result<(ErrorsFile, ResultsFile)> {
    if errors_path == results_path {
        let codes: ResponseCodes = read_json(errors_path)?;
        return Ok((codes.errors, codes.results));
    }
    // Old callers can still provide the original standalone files or override either half.
    let errors = match read_json(errors_path)? {
        ErrorCodesInput::Bundled(codes) => codes.errors,
        ErrorCodesInput::Separate(file) => file,
    };
    let results = match read_json(results_path)? {
        BusinessResultsInput::Bundled(codes) => codes.results,
        BusinessResultsInput::Separate(file) => file,
    };
    Ok((errors, results))
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))
}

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
    code: String,
    path: String,
    /// 原始字面量：可能无前导 /、带尾随空格（归一化前的证据）。
    #[serde(default)]
    raw_path: String,
    #[serde(rename = "match", default)]
    _kind: SurfaceKind,
    #[serde(rename = "refs", default)]
    _refs: u32,
    #[serde(default)]
    note: String,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SurfaceKind {
    #[default]
    Exact,
    Segment,
    Loose,
    Missing,
}

struct SurfaceRow {
    code: String,
    path: String,
    implemented: bool,
}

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
    #[serde(rename = "base", default)]
    _base: Option<String>,
    #[serde(default)]
    fields: Vec<FieldInfoDef>,
}

#[derive(Debug, Clone, Deserialize)]
struct FieldInfoDef {
    name: String,
    #[serde(default)]
    ty: String,
}

#[derive(Debug, Clone, Deserialize)]
struct BodyDef {
    mode: GenBodyMode,
    #[serde(default)]
    fields: Vec<FieldDef>,
}

#[derive(Debug, Clone, Deserialize)]
struct FieldDef {
    name: String,
    /// JSON 线名：第一个是主名，其余是客户端版本差异的兼容别名。
    wire: Vec<String>,
    ty: FieldTy,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    read: FieldRead,
    #[serde(default)]
    command: CommandField,
    /// client（默认，必须是客户端类字段）| compat（客户端类没有该字段，为兼容其它客户端保留）。
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    check: Option<CheckDef>,
}

impl FieldDef {
    fn command_type(&self) -> String {
        let required = match self.command.via {
            CommandRead::Parse => return "i64".into(),
            CommandRead::NonZero => return "bool".into(),
            CommandRead::NonNull => return "Option<serde_json::Value>".into(),
            CommandRead::OrDefault | CommandRead::Required => true,
            _ => self.required && self.ty != FieldTy::StringOrNull,
        };
        let ty = match self.ty {
            FieldTy::String | FieldTy::StringOrInteger | FieldTy::StringOrNumber
            | FieldTy::StringOrNull => "String",
            FieldTy::I64 => "i64",
            FieldTy::Bool => "bool",
            FieldTy::I64List => "Vec<i64>",
            FieldTy::StringList => "Vec<String>",
            FieldTy::I64Items => "Vec<Option<i64>>",
            FieldTy::StringItems => "Vec<Option<String>>",
            FieldTy::Json => return "serde_json::Value".into(),
        };
        if required { ty.to_owned() } else { format!("Option<{ty}>") }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum FieldRead {
    #[default]
    Validate,
    Project,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandField {
    pub name: Option<String>,
    pub or: Option<String>,
    #[serde(default)]
    pub via: CommandRead,
}

impl CommandField {
    fn argument(&self, source: &str) -> Option<String> {
        let target = self.name.as_deref().unwrap_or(source);
        match self.via {
            CommandRead::Skip => None,
            CommandRead::Direct if target == source && self.or.is_none() => Some(source.to_owned()),
            via => {
                let alt = self.or.as_ref().map(|name| format!(", {name}")).unwrap_or_default();
                Some(format!("{target}: {via:?}({source}{alt})"))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum CommandRead {
    #[default]
    Direct,
    Decode,
    DecodeOrDefault,
    OrDefault,
    Required,
    Parse,
    NonNull,
    NonZero,
    Into,
    TryInto,
    Skip,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum JsonShape {
    Object,
    Array,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
struct CheckDef {
    shape: Option<JsonShape>,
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

#[derive(Debug, Clone, Deserialize)]
struct ResponseFieldDef {
    // 缺省由调用方传值。显式 null 对 optional-json 表示省略该字段。
    #[serde(default, deserialize_with = "fixed_value")]
    fixed: Option<Value>,
    /// 生成函数参数名（snake_case，delta 字段除外）；默认同时是 JSON 顶层字段名。
    name: String,
    /// JSON 顶层字段名；与参数名不同时用它（例如 Rust 关键字 "box"）。
    #[serde(default)]
    wire: Option<String>,
    kind: RespKind,
    /// client（默认，必须是客户端响应类字段）| compat（客户端类没有、为兼容保留）。
    #[serde(default)]
    source: Option<String>,
}

fn fixed_value<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(input).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RespKind {
    I64,
    Bool,
    Json,
    OptionalJson,
    Delta,
}

impl RespKind {
    fn parameter_type(self) -> &'static str {
        match self {
            Self::I64 => "i64",
            Self::Bool => "bool",
            Self::Json | Self::Delta => "&[u8]",
            Self::OptionalJson => "Option<&[u8]>",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum GenBodyMode {
    Lenient,
    NullableObject,
    OptionalObject,
    StrictObject,
    JsonObject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
enum FieldTy {
    String,
    StringOrNull,
    StringOrNumber,
    StringOrInteger,
    I64,
    I64List,
    StringList,
    I64Items,
    StringItems,
    Json,
    Bool,
}

impl FieldTy {
    fn projection(self) -> Option<&'static str> {
        match self {
            Self::String => Some("project_string"),
            Self::I64 => Some("project_i64"),
            Self::I64List => Some("project_i64_list"),
            Self::I64Items => Some("project_i64_items"),
            Self::StringItems => Some("project_string_items"),
            _ => None,
        }
    }
    fn accessor(self, required: bool) -> &'static str {
        match (self, required) {
            (Self::String | Self::StringOrNull, false) => "string",
            (Self::String, true) => "required_string",
            (Self::StringOrNull, true) => "required_nullable_string",
            (Self::StringOrInteger, false) => "string_or_integer",
            (Self::StringOrInteger, true) => "required_string_or_integer",
            (Self::StringOrNumber, false) => "string_or_number",
            (Self::StringOrNumber, true) => "required_string",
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
            (Self::I64Items | Self::StringItems, _) => {
                unreachable!("item projections have their own reader")
            }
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
    client: bool,
    check: Option<CheckDef>,
}
#[derive(Debug, Clone, Deserialize)]
struct EndpointDef {
    #[serde(skip)]
    file: PathBuf,
    service: Option<String>,
    path: String,
    method: String,
    #[serde(default)]
    request: Option<String>,
    response: String,
    envelope: String,
    #[serde(rename = "priority", default)]
    _priority: u8,
    #[serde(default = "default_status")]
    status: u16,
    #[serde(default = "default_state")]
    state: String,
    #[serde(rename = "source", default)]
    _source: String,
    #[serde(default)]
    body: Option<BodyDef>,
    query: Option<query::QueryDef>,
    #[serde(default)]
    response_fields: Option<Vec<ResponseFieldDef>>,
    #[serde(default)]
    handler: Option<String>,
    #[serde(default)]
    update: UpdateBinding,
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
    status: u16,
    /// 响应体：静态 JSON 文本，或含一个 `{msg}` 占位符的模板。
    body: String,
    /// 线上响应体里的 `code` 字段值（缺省等于 code）。
    #[serde(default)]
    wire_code: String,
    #[serde(default)]
    note: String,
}

#[derive(Debug, Deserialize)]
struct ResultsFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    results: Vec<ResultDefJson>,
}

#[derive(Debug, Clone, Deserialize)]
struct ResultDefJson {
    code: String,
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
    fn as_str(self) -> &'static str {
        match self {
            Envelope::Plain => "plain",
            Envelope::Delta => "delta",
            Envelope::Init => "init",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResponseFieldRow {
    name: String,
    fixed: Option<String>,
    wire: String,
    kind: RespKind,
    client: bool,
}

struct Row {
    file: PathBuf,
    service: String,
    path: String,
    method: Method,
    request: Option<String>,
    response: String,
    envelope: Envelope,
    status: u16,
    implemented: bool,
    body: Option<BodyRow>,
    response_fields: Option<Vec<ResponseFieldRow>>,
    handler: Option<HandlerDecl>,
    auth: bool,
    client_surface: bool,
    client_types: bool,
}
