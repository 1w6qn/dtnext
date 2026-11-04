//! contract-gen：把 contracts/endpoints.json 生成为 Rust 契约表。
//!
//! 用法：
//!   contract-gen --manifest contracts/endpoints.json --out crates/dtnext-contract/src/generated.rs
//!   contract-gen --manifest contracts/endpoints.json --out ... --check   # CI/本地校验是否最新

use std::collections::BTreeSet;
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
    /// 只校验输出是否与生成结果一致（不一致退出码 1）
    #[arg(long)]
    check: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct Manifest {
    version: u32,
    #[serde(default)]
    endpoints: Vec<EndpointDef>,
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
    StrOrNumber,
    I64,
    I64List,
    StringList,
}

impl FieldTy {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "string" => Ok(Self::Str),
            "string-or-number" => Ok(Self::StrOrNumber),
            "i64" => Ok(Self::I64),
            "i64-list" => Ok(Self::I64List),
            "string-list" => Ok(Self::StringList),
            other => bail!("unsupported body field type: {other}"),
        }
    }
    fn rust_type(self, optional: bool) -> &'static str {
        let base = match self {
            Self::Str | Self::StrOrNumber => "String",
            Self::I64 => "i64",
            Self::I64List => "Vec<i64>",
            Self::StringList => "Vec<String>",
        };
        if !optional {
            return base;
        }
        match self {
            Self::Str | Self::StrOrNumber => "Option<String>",
            Self::I64 => "Option<i64>",
            Self::I64List => "Option<Vec<i64>>",
            Self::StringList => "Option<Vec<String>>",
        }
    }
    fn accessor(self, required: bool) -> &'static str {
        match (self, required) {
            (Self::Str, false) => "string",
            (Self::Str, true) => "required_string",
            (Self::StrOrNumber, false) => "string_or_number",
            (Self::StrOrNumber, true) => "required_string",
            (Self::I64, false) => "i64",
            (Self::I64, true) => "required_i64",
            (Self::I64List, false) => "i64_list",
            (Self::I64List, true) => "required_i64_list",
            (Self::StringList, false) => "string_list",
            (Self::StringList, true) => "required_string_list",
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

struct BodyRow {
    mode: GenBodyMode,
    fields: Vec<FieldRow>,
}

struct FieldRow {
    name: String,
    wire: Vec<String>,
    ty: FieldTy,
    required: bool,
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
    #[serde(default = "default_state")]
    state: String,
    #[serde(default)]
    source: String,
    /// 请求体描述（可选）：有它才生成 parse 与字段提取。
    #[serde(default)]
    body: Option<BodyDef>,
    /// 业务 handler 名（kebab-case，实现端点必填）：生成 Handler 枚举与路由表用。
    #[serde(default)]
    handler: Option<String>,
    /// 是否需要 uid/secret 鉴权（默认 true；server_time 这类公开端点为 false）。
    #[serde(default = "default_auth")]
    auth: bool,
}

fn default_auth() -> bool {
    true
}

fn default_state() -> String {
    "planned".to_string()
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

struct Row {
    service: String,
    path: String,
    method: Method,
    request: Option<String>,
    response: String,
    envelope: Envelope,
    priority: u8,
    implemented: bool,
    source: String,
    body: Option<BodyRow>,
    handler: Option<String>,
    auth: bool,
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
                        bail!("body field name must be a snake_case Rust identifier: {}", f.name);
                    }
                    if !seen_names.insert(f.name.clone()) {
                        bail!("duplicate body field in {}: {}", e.path, f.name);
                    }
                    if f.wire.is_empty() {
                        bail!("body field {} in {} needs at least one wire name", f.name, e.path);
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
                        bail!("required string-or-number field is not supported: {}", f.name);
                    }
                    fields.push(FieldRow {
                        name: f.name.clone(),
                        wire: f.wire.clone(),
                        ty: FieldTy::parse(&f.ty)?,
                        required: f.required,
                    });
                }
                if mode == GenBodyMode::StrictObject && fields.is_empty() {
                    bail!("strict-object body in {} has no fields", e.path);
                }
                Some(BodyRow { mode, fields })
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
        rows.push(Row {
            service: normalize_service(&e.service),
            path: e.path.clone(),
            method,
            request: e.request.clone(),
            response: e.response.clone(),
            envelope,
            priority: e.priority,
            implemented: e.state == "implemented",
            source: e.source.clone(),
            body,
            handler,
            auth: e.auth,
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

fn render(manifest: &Manifest) -> Result<String> {
    let rows = build_rows(manifest)?;
    let mut out = String::new();
    out.push_str("//! @generated by contract-gen from contracts/endpoints.json; DO NOT EDIT.\n");
    out.push_str(&format!("//! manifest schema_version = {}\n", manifest.version));
    out.push_str("\n");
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
    out.push_str("    pub implemented: bool,\n");
    out.push_str("    pub source: &'static str,\n");
    out.push_str("    pub handler: Option<Handler>,\n");
    out.push_str("    /// 是否需要 uid/secret 鉴权。\n");
    out.push_str("    pub auth: bool,\n");
    out.push_str("}\n\n");
    out.push_str(&format!("pub const ENDPOINT_COUNT: usize = {};\n\n", rows.len()));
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
            "    Endpoint {{ service: {:?}, path: {:?}, method: {}, request: {}, response: {:?}, envelope: {}, priority: {}, implemented: {}, source: {:?}, handler: {}, auth: {} }},\n",
            r.service, r.path, r.method.rust(), req, r.response, r.envelope.rust(), r.priority, r.implemented, r.source, handler, r.auth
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
    out.push_str("pub fn find_endpoint(method: Method, path: &str) -> Option<&'static Endpoint> {\n");
    out.push_str("    ENDPOINTS.iter().find(|e| e.method == method && e.path == path)\n");
    out.push_str("}\n\n");
    out.push_str("/// 按服务码查找（允许 service 不带前导 /）。\n");
    out.push_str("pub fn find_by_service(service: &str) -> Option<&'static Endpoint> {\n");
    out.push_str("    let normalized = if service.starts_with('/') { service.to_string() } else { format!(\"/{}\", service) };\n");
    out.push_str("    ENDPOINTS.iter().find(|e| e.service == normalized)\n");
    out.push_str("}\n\n");
    out.push_str("/// 已实现端点（M0 用于状态页/验收）。\n");
    out.push_str("pub fn implemented() -> impl Iterator<Item = &'static Endpoint> {\n    ENDPOINTS.iter().filter(|e| e.implemented)\n}\n");
    render_requests(&rows, &mut out)?;
    Ok(out)
}

/// 生成 request 模块：每个带 body 描述的端点一个请求 struct + parse。
fn render_requests(rows: &[Row], out: &mut String) -> Result<()> {
    let bodied: Vec<(&Row, &BodyRow)> = rows
        .iter()
        .filter_map(|row| row.body.as_ref().map(|body| (row, body)))
        .collect();
    if bodied.is_empty() {
        return Ok(());
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    out.push_str("\n/// 请求体类型与解析：字段别名、缺省语义、类型校验都由这里生成。\n");
    out.push_str("pub mod request {\n");
    out.push_str("    use crate::body::{Body, BodyError, BodyMode};\n");
    for (row, body) in &bodied {
        let name = row
            .request
            .as_deref()
            .context("body without request type")?;
        if !seen.insert(name) {
            bail!("duplicate request type in body declarations: {name}");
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
        out.push_str("            let body = Body::parse(bytes, Self::BODY_MODE)?;\n");
        if body.fields.is_empty() {
            out.push_str("            Ok(Self::default())\n");
        } else {
            out.push_str("            Ok(Self {\n");
            for field in &body.fields {
                let aliases = field
                    .wire
                    .iter()
                    .map(|w| format!("{w:?}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!(
                    "                {}: body.{}(&[{}])?,\n",
                    field.name,
                    field.ty.accessor(field.required),
                    aliases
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

fn main() -> Result<()> {
    let args = Args::parse();
    let text = std::fs::read_to_string(&args.manifest)
        .with_context(|| format!("read manifest {}", args.manifest.display()))?;
    let manifest: Manifest = serde_json::from_str(&text).context("parse manifest json")?;
    let rendered = render(&manifest)?;

    if args.check {
        let existing = std::fs::read_to_string(&args.out).unwrap_or_default();
        if existing != rendered {
            bail!(
                "generated file is stale: {} (run without --check to regenerate)",
                args.out.display()
            );
        }
        println!("contract-gen: up to date ({} endpoints)", manifest.endpoints.len());
        return Ok(());
    }

    if let Some(parent) = args.out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&args.out, &rendered)?;
    println!(
        "contract-gen: wrote {} ({} endpoints)",
        args.out.display(),
        manifest.endpoints.len()
    );
    Ok(())
}