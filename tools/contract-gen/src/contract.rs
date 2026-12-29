mod fields;
mod input;
mod query;
mod render;
mod report;
mod schema;
mod surface;
mod validate;

use fields::{
    CheckDef, CommandField, CommandRead, FieldDef, FieldRead, FieldTy, GenBodyMode, JsonShape,
    RespKind,
};
use input::{FieldSets, load_endpoints, load_response_codes, Manifest, read_json};
use schema::{EndpointDef, Envelope, ErrorDefJson, ErrorsFile, Method, ResultDefJson, ResultsFile};
use surface::{SurfaceCodeDef, SurfaceFile, SurfaceRow, TypeMapEntry, TypeMapFile, TypeRefDef};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;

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
