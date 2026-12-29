//! Cpp2Il 的方法体是占位符。显式 BindToResponse 绑定可直接采信，其余路径靠命名推断。

mod matching;
mod overrides;
mod scan;

use matching::{best_match, candidates, path_words, resolved_fields, response_envelope};
use overrides::{apply_overrides, load_overrides};
use scan::scan_tree;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, clap::Args)]
pub(super) struct Args {
    /// 反编译客户端源码根目录，例如 reference/arknights-2.7.71-csharp。
    #[arg(long)]
    reference: PathBuf,
    /// 提供完整服务路径列表的 ServiceCode 清单。
    #[arg(long, default_value = super::SERVICE_CODES)]
    service_codes: PathBuf,
    /// 手工覆盖清单：启发式匹配不到的路径用人工证据补上。
    #[arg(long, default_value = "protocol/type-overrides.json")]
    overrides: PathBuf,
    #[arg(long, default_value = super::TYPE_MAP)]
    out: PathBuf,
    /// 只校验输出是否与生成结果一致，不写文件。
    #[arg(long)]
    check: bool,
}

#[derive(Debug, Deserialize)]
struct ServiceCodeManifest {
    #[serde(default)]
    codes: Vec<ServiceCodeRow>,
}

#[derive(Debug, Deserialize)]
struct ServiceCodeRow {
    path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    PrefixSuffix,
    PrefixStripped,
    PrefixExact,
    Suffix,
    DomainStripped,
    Exact,
}

impl Tier {
    fn as_str(self) -> &'static str {
        match self {
            Tier::Exact => "exact",
            Tier::DomainStripped => "domain-stripped",
            Tier::Suffix => "suffix",
            Tier::PrefixExact => "prefix-exact",
            Tier::PrefixStripped => "prefix-domain-stripped",
            Tier::PrefixSuffix => "prefix-suffix",
        }
    }
}

#[derive(Debug, Clone)]
struct ClassInfo {
    base: Option<String>,
    root_protocol: bool,
    fields: Vec<FieldInfo>,
}

#[derive(Debug, Clone, Serialize)]
struct FieldInfo {
    name: String,
    ty: String,
}

#[derive(Debug, Deserialize)]
struct OverrideFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    overrides: Vec<OverrideDef>,
}

#[derive(Debug, Clone, Deserialize)]
struct OverrideDef {
    path: String,
    /// 服务码仍在，但当前参考树没有对应 DTO，禁用其他玩法的同名后缀候选。
    #[serde(default)]
    unmatched: bool,
    #[serde(default)]
    request: Option<String>,
    #[serde(default)]
    response: Option<String>,
    /// 新客户端 DTO 不在旧参考树时，必须同时显式声明基类和字段。
    #[serde(default)]
    request_base: Option<String>,
    #[serde(default)]
    response_base: Option<String>,
    /// 响应类未知时，仍可用独立的客户端／抓包依据声明信封。
    #[serde(default)]
    envelope: Option<String>,
    /// 显式请求字段：客户端类字段解析不到（非根协议类、嵌套 struct、SDK 目录）时，
    /// 用人工核对结果补字段，避免「类名正确但 fields 为空」。
    #[serde(default)]
    request_fields: Option<Vec<FieldOverride>>,
    #[serde(default)]
    response_fields: Option<Vec<FieldOverride>>,
    /// 证据（必填）：类名来自哪里、为什么启发式匹配不到。
    #[serde(default)]
    evidence: String,
}

#[derive(Debug, Clone, Deserialize)]
struct FieldOverride {
    name: String,
    ty: String,
}

#[derive(Debug, Clone, Serialize)]
struct Bind {
    path: String,
    response: String,
    location: String,
}

#[derive(Debug, Default)]
struct Scan {
    classes: BTreeMap<String, ClassInfo>,
    binds: Vec<Bind>,
    files: usize,
}

#[derive(Debug, Clone, Serialize)]
struct TypeRef {
    class: String,
    confidence: &'static str,
    base: Option<String>,
    fields: Vec<FieldInfo>,
}

#[derive(Debug, Serialize)]
struct Mapping {
    path: String,
    request: Option<TypeRef>,
    response: Option<TypeRef>,
    envelope: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    evidence: Option<String>,
}

#[derive(Debug, Serialize)]
struct Stats {
    files: usize,
    classes: usize,
    request_classes: usize,
    response_classes: usize,
    paths: usize,
    both: usize,
    request_only: usize,
    response_only: usize,
    unmatched: usize,
    bind_pairs: usize,
    bind_hits: usize,
    manual_overrides: usize,
}

#[derive(Debug, Serialize)]
struct TypeMapFile {
    version: u32,
    source: String,
    note: String,
    stats: Stats,
    ground_truth: Vec<Bind>,
    mappings: Vec<Mapping>,
}

pub(super) fn run(args: Args) -> Result<()> {
    let text = std::fs::read_to_string(&args.service_codes)
        .with_context(|| format!("read service codes {}", args.service_codes.display()))?;
    let manifest: ServiceCodeManifest =
        serde_json::from_str(&text).context("parse service codes json")?;
    if manifest.codes.is_empty() {
        bail!("service-code manifest has no paths");
    }
    let scan = scan_tree(&args.reference)?;
    let overrides = load_overrides(&args.overrides)?;
    if overrides.version > 0 {
        println!(
            "contract-gen type-map: overrides manifest version {}",
            overrides.version
        );
    }
    let rendered = render(&manifest, &scan, &overrides)?;

    super::write_or_check(&args.out, &rendered, args.check)?;
    if args.check {
        println!(
            "contract-gen type-map: up to date ({} paths, {} files scanned, {} manual overrides)",
            manifest.codes.len(),
            scan.files,
            overrides.overrides.len()
        );
        return Ok(());
    }

    println!(
        "contract-gen type-map: wrote {} ({} paths, {} files, {} classes, {} manual overrides)",
        args.out.display(),
        manifest.codes.len(),
        scan.files,
        scan.classes.len(),
        overrides.overrides.len()
    );
    Ok(())
}

use contract_gen::normalize_path;

fn render(manifest: &ServiceCodeManifest, scan: &Scan, overrides: &OverrideFile) -> Result<String> {
    let request_classes = scan
        .classes
        .keys()
        .filter(|name| name.ends_with("Request"))
        .count();
    let response_classes = scan
        .classes
        .keys()
        .filter(|name| name.ends_with("Response"))
        .count();
    let requests = candidates(&scan.classes, "Request");
    let responses = candidates(&scan.classes, "Response");
    let mut mappings: Vec<Mapping> = Vec::with_capacity(manifest.codes.len());
    for row in &manifest.codes {
        let path = normalize_path(&row.path);
        let (words, domain_len) = path_words(&path);
        let request = best_match(&words, domain_len, &requests).map(|(class, tier)| TypeRef {
            fields: resolved_fields(&class, &scan.classes),
            base: scan.classes.get(&class).and_then(|info| info.base.clone()),
            class,
            confidence: tier.as_str(),
        });
        let response = best_match(&words, domain_len, &responses).map(|(class, tier)| TypeRef {
            fields: resolved_fields(&class, &scan.classes),
            base: scan.classes.get(&class).and_then(|info| info.base.clone()),
            class,
            confidence: tier.as_str(),
        });
        let envelope = response
            .as_ref()
            .map(|reference| response_envelope(&reference.class, &scan.classes))
            .unwrap_or("plain");
        mappings.push(Mapping {
            path,
            request,
            response,
            envelope,
            evidence: None,
        });
    }
    mappings.sort_by(|a, b| a.path.cmp(&b.path));
    let applied_overrides = apply_overrides(&mut mappings, overrides, scan)?;
    let mut both = 0usize;
    let mut request_only = 0usize;
    let mut response_only = 0usize;
    let mut unmatched = 0usize;
    for mapping in &mappings {
        match (&mapping.request, &mapping.response) {
            (Some(_), Some(_)) => both += 1,
            (Some(_), None) => request_only += 1,
            (None, Some(_)) => response_only += 1,
            (None, None) => unmatched += 1,
        }
    }
    let bind_hits = scan
        .binds
        .iter()
        .filter(|bind| {
            mappings.iter().any(|mapping| {
                mapping.path == bind.path
                    && mapping
                        .response
                        .as_ref()
                        .map(|response| response.class == bind.response)
                        .unwrap_or(false)
            })
        })
        .count();
    let stats = Stats {
        files: scan.files,
        classes: scan.classes.len(),
        request_classes,
        response_classes,
        paths: mappings.len(),
        both,
        request_only,
        response_only,
        unmatched,
        bind_pairs: scan.binds.len(),
        bind_hits,
        manual_overrides: applied_overrides,
    };
    let out = TypeMapFile {
        version: 1,
        source: "Assembly-CSharp/Torappu with explicit client type overrides".to_string(),
        note: "Path->type candidates derived from client class-name conventions; method bodies are \
               stubbed by Cpp2Il so call sites carry no literals. ground_truth holds the rare \
               BindToResponse<T>(\"path\") bindings used to measure the heuristic. Do not hand-edit: \
               run cargo xtask contract type-map against the reference tree."
            .to_string(),
        stats,
        ground_truth: scan.binds.clone(),
        mappings,
    };
    let mut text = serde_json::to_string_pretty(&out)?;
    text.push('\n');
    Ok(text)
}
