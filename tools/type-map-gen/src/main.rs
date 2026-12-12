//! type-map-gen: extract the client "service path -> request/response class" map.
//!
//! usage:
//!   type-map-gen --reference <reference/arknights-2.7.71-csharp>
//!                --service-codes contracts/service-codes.json
//!                --out contracts/type-map.json [--check]
//!
//! confidence tiers, best first:
//!   exact                    class words equal the path words (/building/assignChar -> BuildingAssignCharRequest)
//!   domain-stripped          class words equal the path words without the leading domain (/user/useItem -> UseItemRequest)
//!   suffix                   class words end with the trailing path words (/account/syncStatus -> PlayerSyncStatusRequest)
//!   prefix-exact / prefix-domain-stripped / prefix-suffix
//!                            same three tiers, but a token may be a prefix of the other (manufacture ~ manufact)
//!
//! The decompiled client is Cpp2Il output: method bodies are stubbed, so call sites carry no
//! literals. The only literal evidence is the rare BindToResponse<T>("path", ...) binding, which is
//! recorded as ground truth; everything else is derived from the path/class-name conventions.
//!
//! Output is deterministic: sorted by path, no timestamps, no absolute machine paths.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::Parser;
use serde::{Deserialize, Serialize};

#[derive(Debug, Parser)]
#[command(
    name = "type-map-gen",
    about = "DoctorateNext client type-map extractor"
)]
struct Args {
    /// Root of the decompiled client tree (e.g. reference/arknights-2.7.71-csharp).
    #[arg(long)]
    reference: PathBuf,
    /// Service-code surface manifest; provides the full path list.
    #[arg(long, default_value = "contracts/service-codes.json")]
    service_codes: PathBuf,
    /// 手工覆盖清单：启发式匹配不到的路径用人工证据补上。
    #[arg(long, default_value = "contracts/type-overrides.json")]
    overrides: PathBuf,
    #[arg(long, default_value = "contracts/type-map.json")]
    out: PathBuf,
    /// Verify the output file is up to date instead of writing it.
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
    /// 显式响应字段，语义同 request_fields。
    #[serde(default)]
    response_fields: Option<Vec<FieldOverride>>,
    /// 证据（必填）：类名来自哪里、为什么启发式匹配不到。
    #[serde(default)]
    evidence: String,
}

/// 手工声明的字段（name/ty 与生成物 TypeRef.fields 同形）。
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
    /// Envelope inferred from the response base chain: delta / init / plain.
    envelope: &'static str,
    /// Set for manual overrides: why the heuristic could not find this mapping.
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

fn main_inner() -> Result<()> {
    let args = Args::parse();
    let text = std::fs::read_to_string(&args.service_codes)
        .with_context(|| format!("read service codes {}", args.service_codes.display()))?;
    let manifest: ServiceCodeManifest =
        dtnext_json::from_str(&text).context("parse service codes json")?;
    if manifest.codes.is_empty() {
        bail!("service-code manifest has no paths");
    }
    let scan = scan_tree(&args.reference)?;
    let overrides = load_overrides(&args.overrides)?;
    if overrides.version > 0 {
        println!(
            "type-map-gen: overrides manifest version {}",
            overrides.version
        );
    }
    let rendered = render(&manifest, &scan, &overrides)?;

    if args.check {
        let existing = std::fs::read_to_string(&args.out).unwrap_or_default();
        if existing != rendered {
            bail!(
                "generated file is stale: {} (run without --check to regenerate)",
                args.out.display()
            );
        }
        println!(
            "type-map-gen: up to date ({} paths, {} files scanned, {} manual overrides)",
            manifest.codes.len(),
            scan.files,
            overrides.overrides.len()
        );
        return Ok(());
    }

    if let Some(parent) = args.out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&args.out, &rendered)?;
    println!(
        "type-map-gen: wrote {} ({} paths, {} files, {} classes, {} manual overrides)",
        args.out.display(),
        manifest.codes.len(),
        scan.files,
        scan.classes.len(),
        overrides.overrides.len()
    );
    Ok(())
}

fn load_overrides(path: &Path) -> Result<OverrideFile> {
    if !path.exists() {
        return Ok(OverrideFile {
            version: 0,
            overrides: Vec::new(),
        });
    }
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("read type overrides {}", path.display()))?;
    if text.trim().is_empty() {
        return Ok(OverrideFile {
            version: 0,
            overrides: Vec::new(),
        });
    }
    let parsed: OverrideFile = dtnext_json::from_str(&text).context("parse type overrides json")?;
    Ok(parsed)
}

fn scan_tree(root: &Path) -> Result<Scan> {
    if !root.is_dir() {
        bail!("reference tree not found: {}", root.display());
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries =
            std::fs::read_dir(&dir).with_context(|| format!("read dir {}", dir.display()))?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("cs") {
                paths.push(path);
            }
        }
    }
    paths.sort();

    let mut scan = Scan::default();
    for path in &paths {
        let source = std::fs::read_to_string(path).unwrap_or_default();
        let relative = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        scan.files += 1;
        scan_file(&source, &relative, is_root_protocol(&relative), &mut scan);
    }
    scan.binds
        .sort_by(|a, b| a.path.cmp(&b.path).then(a.response.cmp(&b.response)));
    scan.binds
        .dedup_by(|a, b| a.path == b.path && a.response == b.response);
    Ok(scan)
}

/// Protocol classes live directly under Assembly-CSharp/Torappu/*.cs (one class per file).
fn is_root_protocol(relative: &str) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    parts.len() == 3
        && parts[0] == "Assembly-CSharp"
        && parts[1] == "Torappu"
        && parts[2].ends_with(".cs")
}

fn scan_file(source: &str, relative: &str, root_protocol: bool, scan: &mut Scan) {
    let mut current: Option<String> = None;
    let mut in_body = false;
    for raw_line in source.lines() {
        let line = raw_line.trim();
        if let Some((name, base)) = parse_class_decl(line) {
            scan.classes.entry(name.clone()).or_insert(ClassInfo {
                base,
                root_protocol,
                fields: Vec::new(),
            });
            current = Some(name);
            in_body = true;
            continue;
        }
        if !in_body {
            continue;
        }
        if line == "}" {
            in_body = false;
            current = None;
            continue;
        }
        if !root_protocol {
            continue;
        }
        let Some(class_name) = current.as_ref() else {
            continue;
        };
        let Some(field) = parse_field(line) else {
            continue;
        };
        if let Some(info) = scan.classes.get_mut(class_name) {
            if !info
                .fields
                .iter()
                .any(|existing| existing.name == field.name)
            {
                info.fields.push(field);
            }
        }
    }
    for bind in parse_binds(source, relative) {
        scan.binds.push(bind);
    }
}

fn parse_class_decl(line: &str) -> Option<(String, Option<String>)> {
    if !line.starts_with("public ") || !line.contains(" class ") {
        return None;
    }
    let after = &line[line.find(" class ")? + " class ".len()..];
    let name: String = after
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        return None;
    }
    let rest = &after[name.len()..];
    let base = rest.split_once(':').and_then(|(_, tail)| {
        let candidate = tail
            .trim()
            .split(|c: char| c == ' ' || c == '{' || c == ',' || c == '<')
            .next()
            .unwrap_or("")
            .trim();
        if candidate.is_empty() || candidate == "where" {
            None
        } else {
            Some(candidate.to_string())
        }
    });
    Some((name, base))
}

fn parse_field(line: &str) -> Option<FieldInfo> {
    if !line.starts_with("public ") || !line.ends_with(';') || line.contains('(') {
        return None;
    }
    let rest = line["public ".len()..].trim_end_matches(';').trim();
    // Cpp2Il 的字段常常带初始化器（public long ts = -1L;），要先去初始化器再拆类型和名字。
    let decl = rest.split('=').next().unwrap_or(rest).trim();
    // 字段名是最后一个空白分隔的 token：泛型类型（Dictionary<string, List<ItemBundle>>）
    // 自身可能含空格，不能按第一个空格切类型/名字。
    let (ty, name) = decl.rsplit_once(char::is_whitespace)?;
    let ty = ty.trim();
    let name = name.trim();
    if ty.is_empty() || name.is_empty() {
        return None;
    }
    // 修饰符不是字段：public static int foo; 之类不能在根协议类里当数据字段。
    if ty
        .split_whitespace()
        .any(|word| matches!(word, "static" | "const" | "readonly"))
    {
        return None;
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some(FieldInfo {
        name: name.to_string(),
        ty: ty.to_string(),
    })
}

fn parse_binds(source: &str, relative: &str) -> Vec<Bind> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(found) = source[cursor..].find("BindToResponse") {
        let after_name = cursor + found + "BindToResponse".len();
        let line_no = source[..cursor + found].lines().count();
        cursor = after_name;
        let Some(rest) = source[after_name..].strip_prefix('<') else {
            continue;
        };
        let Some(gt) = rest.find('>') else { continue };
        let class = rest[..gt].trim();
        let tail = rest[gt + 1..].trim_start();
        let Some(tail) = tail.strip_prefix('(') else {
            continue;
        };
        let tail = tail.trim_start();
        let Some(tail) = tail.strip_prefix('"') else {
            continue;
        };
        let Some(end) = tail.find('"') else { continue };
        out.push(Bind {
            path: normalize_path(&tail[..end]),
            response: class.to_string(),
            location: format!("{relative}:{line_no}"),
        });
    }
    out
}

fn normalize_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{}", trimmed.trim_start_matches('/'))
    }
}

fn split_words(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let mut words = Vec::new();
    let mut start = 0usize;
    for i in 1..chars.len() {
        let prev = chars[i - 1];
        let cur = chars[i];
        let next_lower = chars
            .get(i + 1)
            .map(|c| c.is_ascii_lowercase())
            .unwrap_or(false);
        let boundary = (prev.is_ascii_lowercase() || prev.is_ascii_digit())
            && cur.is_ascii_uppercase()
            || (prev.is_ascii_uppercase() && cur.is_ascii_uppercase() && next_lower)
            || (prev.is_ascii_alphabetic() && cur.is_ascii_digit())
            || (prev.is_ascii_digit() && cur.is_ascii_alphabetic());
        if boundary {
            if start < i {
                words.push(
                    chars[start..i]
                        .iter()
                        .collect::<String>()
                        .to_ascii_lowercase(),
                );
            }
            start = i;
        }
    }
    if start < chars.len() {
        words.push(
            chars[start..]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase(),
        );
    }
    words
}

fn path_words(path: &str) -> Vec<String> {
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .flat_map(split_words)
        .collect()
}

fn token_matches(left: &str, right: &str, allow_prefix: bool) -> bool {
    if left == right {
        return true;
    }
    if !allow_prefix || left.len() < 4 || right.len() < 4 {
        return false;
    }
    left.starts_with(right) || right.starts_with(left)
}

fn tier_for(candidate: &[String], path: &[String], allow_prefix: bool) -> Option<Tier> {
    let same = |left: &str, right: &str| token_matches(left, right, allow_prefix);
    if candidate.len() == path.len() && candidate.iter().zip(path).all(|(c, p)| same(c, p)) {
        return Some(if allow_prefix {
            Tier::PrefixExact
        } else {
            Tier::Exact
        });
    }
    let stripped = &path[1.min(path.len())..];
    if candidate.len() == stripped.len() && candidate.iter().zip(stripped).all(|(c, p)| same(c, p))
    {
        return Some(if allow_prefix {
            Tier::PrefixStripped
        } else {
            Tier::DomainStripped
        });
    }
    if path.len() >= 3 && !stripped.is_empty() && stripped.len() <= candidate.len() {
        let tail = &candidate[candidate.len() - stripped.len()..];
        if tail.iter().zip(stripped).all(|(c, p)| same(c, p)) {
            return Some(if allow_prefix {
                Tier::PrefixSuffix
            } else {
                Tier::Suffix
            });
        }
    }
    None
}

struct Candidate<'a> {
    name: &'a str,
    root_protocol: bool,
    words: Vec<String>,
}

// 所有匹配规则都对齐末词。短词必须相等，允许前缀匹配时至少前四个字节相同。
fn match_key(words: &[String]) -> &[u8] {
    let last = words.last().map_or(&[][..], |word| word.as_bytes());
    &last[..last.len().min(4)]
}

type Candidates<'a> = BTreeMap<Vec<u8>, Vec<Candidate<'a>>>;

fn candidates<'a>(classes: &'a BTreeMap<String, ClassInfo>, suffix: &str) -> Candidates<'a> {
    let mut index = Candidates::new();
    for (name, info) in classes {
        if !name.ends_with(suffix) {
            continue;
        }
        let mut words = split_words(name);
        if words.len() < 2 {
            continue;
        }
        words.pop();
        index.entry(match_key(&words).to_vec()).or_default().push(Candidate {
            name,
            root_protocol: info.root_protocol,
            words,
        });
    }
    index
}

fn best_match(words: &[String], candidates: &Candidates<'_>) -> Option<(String, Tier)> {
    candidates
        .get(match_key(words))?
        .iter()
        .filter_map(|candidate| {
            let tier = tier_for(&candidate.words, words, false)
                .or_else(|| tier_for(&candidate.words, words, true))?;
            Some((
                tier,
                candidate.root_protocol,
                candidate.words.len(),
                std::cmp::Reverse(candidate.name),
            ))
        })
        .max()
        .map(|(tier, _, _, std::cmp::Reverse(name))| (name.to_owned(), tier))
}

fn response_envelope(class: &str, classes: &BTreeMap<String, ClassInfo>) -> &'static str {
    let mut cursor = Some(class.to_string());
    for _ in 0..6 {
        let Some(name) = cursor else { break };
        match name.as_str() {
            "PlayerDeltaResponse" => return "delta",
            "PlayerInitResponse" => return "init",
            _ => {}
        }
        cursor = classes.get(&name).and_then(|info| info.base.clone());
    }
    "plain"
}

fn resolved_fields(class: &str, classes: &BTreeMap<String, ClassInfo>) -> Vec<FieldInfo> {
    let mut chain: Vec<Vec<FieldInfo>> = Vec::new();
    let mut cursor = Some(class.to_string());
    for _ in 0..6 {
        let Some(name) = cursor else { break };
        let Some(info) = classes.get(&name) else {
            break;
        };
        chain.push(info.fields.clone());
        cursor = info.base.clone();
    }
    let mut out: Vec<FieldInfo> = Vec::new();
    for fields in chain.iter().rev() {
        for field in fields {
            if !out.iter().any(|existing| existing.name == field.name) {
                out.push(field.clone());
            }
        }
    }
    out
}

fn override_type_ref(
    class: &str,
    scan: &Scan,
    path: &str,
    explicit_fields: Option<&[FieldOverride]>,
    explicit_base: Option<&str>,
) -> Result<TypeRef> {
    let info = scan.classes.get(class);
    if info.is_none() && !(explicit_fields.is_some() && explicit_base.is_some()) {
        bail!(
            "type override for {} references unknown client class {}",
            path,
            class
        );
    }
    let fields = match explicit_fields {
        Some(list) => list
            .iter()
            .map(|field| FieldInfo {
                name: field.name.clone(),
                ty: field.ty.clone(),
            })
            .collect(),
        None => resolved_fields(class, &scan.classes),
    };
    Ok(TypeRef {
        class: class.to_string(),
        confidence: "manual-override",
        base: match info {
            Some(info) => info.base.clone(),
            None => explicit_base.map(str::to_owned),
        },
        fields,
    })
}

/// 应用手工覆盖：启发式覆盖不到的路径必须由人工证据补（evidence 非空）。
fn apply_overrides(
    mappings: &mut [Mapping],
    overrides: &OverrideFile,
    scan: &Scan,
) -> Result<usize> {
    let mut applied = 0usize;
    for def in &overrides.overrides {
        if def.evidence.trim().is_empty() {
            bail!("type override for {} needs evidence", def.path);
        }
        if def.request.is_none() && def.response.is_none() {
            bail!(
                "type override for {} declares neither request nor response",
                def.path
            );
        }
        if (def.request_fields.is_some() || def.request_base.is_some()) && def.request.is_none() {
            bail!(
                "type override for {} declares request fields/base without request class",
                def.path
            );
        }
        if (def.response_fields.is_some() || def.response_base.is_some()) && def.response.is_none() {
            bail!(
                "type override for {} declares response fields/base without response class",
                def.path
            );
        }
        let path = normalize_path(&def.path);
        let index = mappings.partition_point(|mapping| mapping.path < path);
        if mappings.get(index).is_none_or(|mapping| mapping.path != path) {
            bail!("type override for {} is not a service path", path);
        }
        let request = match def.request.as_deref() {
            None => mappings[index].request.clone(),
            Some(class) => Some(override_type_ref(
                class,
                scan,
                &path,
                def.request_fields.as_deref(),
                def.request_base.as_deref(),
            )?),
        };
        let response = match def.response.as_deref() {
            None => mappings[index].response.clone(),
            Some(class) => Some(override_type_ref(
                class,
                scan,
                &path,
                def.response_fields.as_deref(),
                def.response_base.as_deref(),
            )?),
        };
        let envelope = match def.envelope.as_deref() {
            Some("plain") => "plain",
            Some("delta") => "delta",
            Some("init") => "init",
            Some(value) => bail!("type override for {} has unknown envelope {}", path, value),
            None => response
                .as_ref()
                .map(|reference| response_envelope(&reference.class, &scan.classes))
                .unwrap_or("plain"),
        };
        mappings[index] = Mapping {
            path,
            request,
            response,
            envelope,
            evidence: Some(def.evidence.clone()),
        };
        applied += 1;
    }
    Ok(applied)
}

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
        let words = path_words(&path);
        let request = best_match(&words, &requests).map(|(class, tier)| TypeRef {
            fields: resolved_fields(&class, &scan.classes),
            base: scan.classes.get(&class).and_then(|info| info.base.clone()),
            class,
            confidence: tier.as_str(),
        });
        let response = best_match(&words, &responses).map(|(class, tier)| TypeRef {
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
        source: "reference/arknights-2.7.71-csharp (Cpp2Il decompiled client 2.7.71)".to_string(),
        note: "Path->type candidates derived from client class-name conventions; method bodies are \
               stubbed by Cpp2Il so call sites carry no literals. ground_truth holds the rare \
               BindToResponse<T>(\"path\") bindings used to measure the heuristic. Do not hand-edit: \
               run scripts/type-map.ps1 against the reference tree."
            .to_string(),
        stats,
        ground_truth: scan.binds.clone(),
        mappings,
    };
    let mut text = serde_json::to_string_pretty(&out)?;
    text.push('\n');
    Ok(text)
}

fn main() -> std::process::ExitCode {
    dtnext_log::cli("type-map-gen", main_inner)
}
