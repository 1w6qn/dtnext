use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{
    Kind, Package, Schema,
    manifest::{PackageManifest, PackageTable},
    resources::{self, OpenedRelease, sha256},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::validate_fbo;

#[derive(Default)]
pub(crate) struct VerifyOptions<'a> {
    pub package: Option<&'a Path>,
    pub resource_root: Option<&'a Path>,
    pub release: Option<&'a str>,
    pub complete: bool,
    pub contract: Option<&'a Path>,
    pub rule_data_dir: Option<&'a Path>,
    pub require_rule_data: &'a [String],
    pub require_table: &'a [String],
    pub optional_table: &'a [String],
    pub expect_content_hash: Option<&'a str>,
    pub expect_fingerprint: Option<&'a str>,
    pub json: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Contract {
    version: u32,
    #[serde(default)]
    required_tables: Vec<String>,
    #[serde(default)]
    optional_tables: Vec<String>,
    #[serde(default)]
    probes: Vec<Probe>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Probe {
    table: String,
    container: Option<String>,
    key: Option<String>,
    class: Option<String>,
    field: Option<String>,
    pointer: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    schema_type: Option<String>,
    slot: Option<usize>,
    #[serde(default)]
    optional: bool,
}

struct Report {
    data: Value,
    artifacts: BTreeMap<String, String>,
    issues: Vec<Value>,
    failures: usize,
}

impl Report {
    fn new() -> Self {
        Self {
            data: json!({"formatVersion": 1, "release": null, "packagePath": null, "packageIntegrity":"notChecked",
                "workflow":{"status":"notChecked"}, "tables": [], "probes": []}),
            artifacts: BTreeMap::new(),
            failures: 0,
            issues: Vec::new(),
        }
    }

    fn issue(&mut self, code: &str, subject: &str, error: &str, hint: &str, fatal: bool) {
        self.failures += usize::from(fatal);
        self.issues.push(
            json!({"code":code,"subject":subject,"detail":error,"hint":hint,
            "severity":if fatal {"error"} else {"notice"}}),
        );
    }

    fn read(&mut self, root: &Path, relative: &str, subject: &str) -> Option<Vec<u8>> {
        let path = match resources::safe_relative(relative) {
            Ok(path) => path,
            Err(e) => {
                self.issue(
                    "invalidRegisteredPath",
                    subject,
                    &e.to_string(),
                    "核对 manifest.json 中登记的相对路径",
                    true,
                );
                return None;
            }
        };
        match fs::read(root.join(path)) {
            Ok(bytes) => {
                self.artifacts.insert(relative.to_owned(), sha256(&bytes));
                Some(bytes)
            }
            Err(err) => {
                let code = if err.kind() == ErrorKind::NotFound {
                    "registeredFileMissing"
                } else {
                    "fileReadFailed"
                };
                self.issue(
                    code,
                    subject,
                    &format!("{relative}: {err}"),
                    "从同一内容包恢复该文件，再重跑 verify；不要借用其他发布的文件",
                    true,
                );
                None
            }
        }
    }

    fn fingerprint(&self) -> String {
        // 包含实际读取的 manifest、表、schema 和索引；与 content_hash 分开，不改包目录身份。
        sha256(
            serde_json::to_vec(&self.artifacts)
                .expect("string map serializes")
                .as_slice(),
        )
    }

    fn finish(mut self, json_output: bool) -> Result<BTreeMap<String, String>> {
        // Package integrity and workflow validation are separate; no probe means no workflow verdict.
        if json_output {
            self.data["ok"] = json!(self.failures == 0);
            self.data["issues"] = json!(self.issues);
            self.data["artifacts"] = json!(self.artifacts);
            println!("{}", self.data);
        } else {
            for i in &self.issues {
                let (code, subject, detail, hint) = (
                    i["code"].as_str().unwrap_or(""),
                    i["subject"].as_str().unwrap_or(""),
                    i["detail"].as_str().unwrap_or(""),
                    i["hint"].as_str().unwrap_or(""),
                );
                dtnext_log::diagnostic!("{code} [{subject}]: {detail}。{hint}");
            }
            dtnext_log::diagnostic!(
                "verify: ok={} package={} content_hash={} fingerprint={} tables={} scope={}",
                self.failures == 0,
                self.data["packagePath"],
                self.data["contentHash"],
                self.data["packageFingerprint"],
                self.data["tables"].as_array().map_or(0, Vec::len),
                self.data["workflow"]
            );
        }
        ensure!(
            self.failures == 0,
            "package verification failed: {} error(s)",
            self.failures
        );
        Ok(self.artifacts)
    }
}

pub(crate) fn verify(package: &Path) -> Result<BTreeMap<String, String>> {
    verify_with(VerifyOptions {
        package: Some(package),
        ..Default::default()
    })
}

pub(crate) fn verify_with(options: VerifyOptions<'_>) -> Result<BTreeMap<String, String>> {
    let mut rpt = Report::new();
    if let Err(err) = inspect(&options, &mut rpt) {
        rpt.issue(
            "verificationUnavailable",
            "verify",
            &format!("{err:#}"),
            "核对此次指定的文件、发布或校验契约，再以同一命令重试",
            true,
        );
    }
    rpt.finish(options.json)
}

fn locate(options: &VerifyOptions<'_>, report: &mut Report) -> Result<PathBuf> {
    if let Some(path) = options.package {
        let path = path.canonicalize().context("内容包目录不存在或不可读")?;
        let summary = options.rule_data_dir.map(|dir| {
            Package::open(&path)?.with_rule_data_dir(dir).map(|package| package.rule_data_summary())
        }).transpose()?.flatten();
        report_rule_data(options, report, summary.as_ref());
        return Ok(path);
    }
    let root = options
        .resource_root
        .context("必须指定内容包或发布根目录")?;
    let opened = match options.release {
        Some(id) => OpenedRelease::open(root, id)
            .with_context(|| format!("指定发布 {id} 缺失、损坏或无法加载")),
        None => OpenedRelease::current_if_present(root)?
            .context("发布根目录没有 current.json；可通过 --release 指定已有发布"),
    };
    let opened = opened?;
    let release = opened.release;
    report_rule_data(options, report, release.rule_data.as_ref());
    report.data["release"] = json!({"releaseId":release.id,"clientVersion":release.manifest.client_version,
        "resVersion":release.manifest.res_version,"verified":true});
    release
        .package_path()
        .context("指定发布不含内容包")?
        .canonicalize()
        .context("定位已核验发布的内容包")
}

fn report_rule_data(
    options: &VerifyOptions<'_>,
    report: &mut Report,
    summary: Option<&dtnext_data::rule_data::Summary>,
) {
    report.data["ruleData"] = json!(summary);
    for name in options.require_rule_data {
        if summary.is_none_or(|data| !data.names.contains(name)) {
            report.issue(
                "requiredRuleDataMissing", name, "所选内容没有这一规则",
                "选择已登记且与该版本匹配的规则发布或独立目录", true,
            );
        }
    }
}

fn inspect(o: &VerifyOptions<'_>, out: &mut Report) -> Result<()> {
    let root = locate(o, out)?;
    out.data["packagePath"] = json!(root);
    let Some(bytes) = out.read(&root, "manifest.json", "manifest") else {
        return Ok(());
    };
    let manifest: PackageManifest =
        dtnext_json::from_slice(&bytes).context("manifest.json 格式无效")?;
    let (tables, hash) = inspect_tables(&root, &manifest, out)?;
    out.data["declaredContentHash"] = json!(manifest.content_hash);
    out.data["computedContentHash"] = json!(hash);
    out.data["expectedTableCount"] = json!(manifest.expected_tables);
    if manifest.content_hash.is_empty() {
        out.issue(
            "contentHashUnknown",
            "manifest",
            "未登记 content_hash",
            "若需精确身份，请使用校验过的发布或指纹",
            false,
        );
    } else if let Some(hash) = hash.filter(|computed| *computed != manifest.content_hash) {
        out.issue(
            "contentHashMismatch",
            "manifest",
            &format!("清单 {}，重算 {hash}", manifest.content_hash),
            "核对是否选错包，或重新生成清单",
            true,
        );
    } else if out.failures == 0 {
        out.data["contentHash"] = json!(manifest.content_hash);
    }
    if o.expect_content_hash
        .is_some_and(|expect| out.data["contentHash"].as_str() != Some(expect))
    {
        out.issue(
            "unexpectedContentHash",
            "manifest",
            "未匹配 --expect-content-hash",
            "用目标发布的内容包重试",
            true,
        );
    }
    if manifest
        .table_count
        .is_some_and(|count| count != manifest.tables.len())
    {
        out.issue(
            "tableCountMismatch",
            "manifest",
            "table_count 与登记表数量不符",
            "核对 manifest.json，不要直接改包目录名",
            true,
        );
    }
    if let Some(count) = manifest
        .expected_tables
        .filter(|n| *n > manifest.tables.len())
    {
        out.issue(
            "partialPackage",
            "manifest",
            &format!("登记 {}/{} 张表", manifest.tables.len(), count),
            "这可能是有效的部分包。用 --contract 或 --complete 按需要核对范围",
            false,
        );
    }
    inspect_schema(&root, &manifest, out);
    if out.failures == 0 {
        out.data["packageFingerprint"] = json!(out.fingerprint());
    }
    if o.expect_fingerprint
        .is_some_and(|v| out.data["packageFingerprint"].as_str() != Some(v))
    {
        out.issue(
            "unexpectedFingerprint",
            "package",
            "与 --expect-fingerprint 不一致",
            "比较报告 artifacts 中的 manifest、schema、表及索引 SHA-256",
            true,
        );
    }
    let intact = out.failures == 0;
    out.data["packageIntegrity"] = json!(if intact {
        "verifiedRegisteredFiles"
    } else {
        "failed"
    });
    workflow(o, &root, &tables, out, intact)
}
fn inspect_tables(
    root: &Path,
    manifest: &PackageManifest,
    out: &mut Report,
) -> Result<(BTreeSet<String>, Option<String>)> {
    let mut declared = BTreeSet::new();
    let mut hasher = Sha256::new();
    let mut payloads_complete = true;
    let mut tables: Vec<_> = manifest.tables.iter().collect();
    tables.sort_by(|a, b| a.name.cmp(&b.name));
    for table in tables {
        let name = &table.name;
        let before = out.failures;
        let valid =
            !name.is_empty() && !name.contains([':', '\r', '\n']) && declared.insert(name.clone());
        if !valid {
            out.issue(
                "invalidTableRegistration",
                name,
                "表名缺失、重复或无效",
                "修正内容包清单，保持每张表只登记一次",
                true,
            );
        }
        if let Some(bytes) = out.read(root, &table.file, name) {
            let actual = &out.artifacts[&table.file];
            for part in [name.as_str(), ":", table.encoding(), ":", actual, "\n"] {
                hasher.update(part.as_bytes());
            }
            if table.payload_sha256.as_deref() != Some(actual) {
                out.issue(
                    "payloadHashMismatch",
                    name,
                    &format!(
                        "{}: 清单 {:?}，实际 {actual}",
                        table.file, table.payload_sha256
                    ),
                    "用该内容包原表恢复，或重新构建",
                    true,
                );
            }
            if table.payload_bytes.is_some_and(|want| want != bytes.len()) {
                out.issue(
                    "payloadSizeMismatch",
                    name,
                    &format!("{}: 实际 {} B", table.file, bytes.len()),
                    "核对清单和同版本表文件",
                    true,
                );
            }
            let payload = match table.encoding() {
                "fbo" => validate_fbo(&bytes),
                "aes-json" => dtnext_json::from_slice::<Value>(&bytes)
                    .map(|_| ())
                    .context("JSON 解码失败"),
                other => Err(anyhow::anyhow!("未知载荷编码 {other}")),
            };
            if let Err(e) = payload {
                out.issue(
                    "invalidPayload",
                    name,
                    &format!("{}: {e:#}", table.file),
                    "确认表与清单来自同一次构建",
                    true,
                );
            }
            inspect_indexes(root, table, bytes.len(), out);
        } else {
            // 分开报告同一张表下丢失的索引，避免修完一个文件才看到下一个。
            payloads_complete = false;
            inspect_indexes(root, table, 0, out);
        }
        out.data["tables"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":name,"file":table.file,
            "status":if out.failures == before {"verified"}else{"invalid"}}));
    }
    Ok((
        declared,
        payloads_complete.then(|| format!("{:x}", hasher.finalize())),
    ))
}

fn inspect_indexes(root: &Path, table: &PackageTable, size: usize, out: &mut Report) {
    let mut used = BTreeSet::new();
    for idx in table.indexes.iter().flatten() {
        let subject = format!("{}/{}", table.name, idx.field);
        let valid = table.encoding() == "fbo" && !idx.field.is_empty() && used.insert(&idx.field);
        if !valid {
            out.issue(
                "invalidIndexRegistration",
                &subject,
                "容器名缺失、重复或表不是 FBO",
                "核对 manifest.json 中 indexes 的登记",
                true,
            );
        }
        if let Some(raw) = out.read(root, &idx.file, &subject) {
            let verified =
                dtnext_data::index::validate_index_for_table(&raw, (size != 0).then_some(size));
            let kind = match idx.key_kind.as_deref() {
                None => None,
                Some("u32") => Some(0),
                Some("utf8") => Some(1),
                Some(_) => Some(u8::MAX),
            };
            let error = match verified {
                Ok((count, actual))
                    if kind.is_some_and(|v| v != actual)
                        || idx.count.is_some_and(|v| v != count) =>
                {
                    Some(format!(
                        "登记 count/key_kind {:?}/{:?} 与实际 {count}/{actual} 不符",
                        idx.count, idx.key_kind
                    ))
                }
                Ok(_) => None,
                Err(e) => Some(format!("{e:#}")),
            };
            if let Some(detail) = error {
                out.issue(
                    "invalidIndex",
                    &subject,
                    &format!("{}: {detail}", idx.file),
                    "使用本包的正确 schema 重新生成索引；勿覆盖有效发布",
                    true,
                );
            }
        }
    }
}

fn inspect_schema(root: &Path, manifest: &PackageManifest, out: &mut Report) {
    let file = manifest.schema_file();
    if !manifest.requires_schema() && !root.join(file).exists() {
        out.data["schema"] = json!({"status":"absent"});
        return;
    }
    let before = out.failures;
    let actual =
        out.read(root, file, "schema")
            .and_then(|bytes| match Schema::from_bytes(&bytes) {
                Ok(schema) => Some(schema),
                Err(e) => {
                    out.issue(
                        "invalidSchema",
                        "schema",
                        &format!("{file}: {e:#}"),
                        "生成对应内容包的 schema，不要使用其他发布的 schema",
                        true,
                    );
                    None
                }
            });
    let Some(schema) = actual else {
        out.data["schema"] = json!({"status":"invalid","file":file});
        return;
    };
    let (classes, enums) = (schema.class_count(), schema.declared_enum_count());
    if manifest.schema.as_ref().is_some_and(|s| {
        s.classes.is_some_and(|want| want != classes) || s.enums.is_some_and(|want| want != enums)
    }) {
        out.issue(
            "schemaCountMismatch",
            "schema",
            &format!("{file}: 实际类 {classes} 个，枚举 {enums} 个"),
            "核对 schema 文件与清单是否配套；旧包请按原发布恢复",
            true,
        );
    }
    if classes == 0
        && manifest
            .tables
            .iter()
            .any(|t| t.encoding() == "fbo" && t.indexes.iter().flatten().next().is_some())
    {
        out.issue(
            "emptySchema",
            "schema",
            file,
            "含索引的 FBO 无类字段定义，重新索引后再校验",
            true,
        );
    }
    out.data["schema"] = json!({"status":if before == out.failures {"verified"}else{"invalid"},
        "file":file,"classes":classes,"enums":enums,"sha256":out.artifacts[file]});
}

fn workflow(
    o: &VerifyOptions<'_>,
    root: &Path,
    tables: &BTreeSet<String>,
    out: &mut Report,
    intact: bool,
) -> Result<()> {
    let mut contract = if let Some(path) = o.contract {
        let bytes = fs::read(path).with_context(|| format!("读取契约 {}", path.display()))?;
        let parsed: Contract = dtnext_json::from_slice(&bytes).context("校验契约格式无效")?;
        ensure!(
            parsed.version == 1,
            "不支持的校验契约版本 {}",
            parsed.version
        );
        out.data["contractSha256"] = json!(sha256(&bytes));
        parsed
    } else {
        Contract::default()
    };
    contract.required_tables.extend_from_slice(o.require_table);
    contract.optional_tables.extend_from_slice(o.optional_table);
    if o.complete {
        contract
            .required_tables
            .extend(crate::tables::TABLE_NAMES.iter().map(|s| (*s).to_owned()));
    }
    let mut required: BTreeSet<_> = contract
        .required_tables
        .iter()
        .map(String::as_str)
        .collect();
    let mut optional: BTreeSet<_> = contract
        .optional_tables
        .iter()
        .map(String::as_str)
        .collect();
    for p in &contract.probes {
        p.validate()?;
        if p.optional {
            optional.insert(&p.table);
        } else {
            required.insert(&p.table);
        }
    }
    ensure!(
        required
            .iter()
            .chain(optional.iter())
            .all(|s| !s.trim().is_empty()),
        "契约表名不能为空"
    );
    optional.retain(|name| !required.contains(name));
    let absent_required: Vec<_> = required
        .iter()
        .filter(|name| !tables.contains(**name))
        .copied()
        .collect();
    let absent_optional: Vec<_> = optional
        .iter()
        .filter(|name| !tables.contains(**name))
        .copied()
        .collect();
    let before = out.failures;
    for name in &absent_required {
        out.issue(
            "requiredTableAbsent",
            name,
            "未登记于 manifest.json",
            "改用提供该表的发布或缩小到实际工作流；独立部分包无需 --complete",
            true,
        );
    }
    for name in &absent_optional {
        out.issue(
            "optionalTableAbsent",
            name,
            "未登记于 manifest.json",
            "这项依赖可选；不影响本次校验",
            false,
        );
    }
    let selected: BTreeSet<_> = contract
        .probes
        .iter()
        .map(|p| p.table.as_str())
        .filter(|t| tables.contains(*t))
        .collect();
    let selected: Vec<_> = selected.into_iter().collect();
    let package = if intact && !selected.is_empty() {
        Some(Package::open_tables(root, &selected).context("按工作流打开表或 schema 失败")?)
    } else {
        None
    };
    for probe in &contract.probes {
        let status = if absent_optional.contains(&probe.table.as_str()) {
            "optionalTableAbsent"
        } else if !tables.contains(&probe.table) {
            "requiredTableAbsent"
        } else if let Some(package) = &package {
            if let Err(e) = probe.run(package) {
                out.issue(
                    "probeFailed",
                    &probe.subject(),
                    &format!("{e:#}"),
                    "对照该发布 schema、索引与记录；旧包只在显式验证通过的工作流使用",
                    true,
                );
                "failed"
            } else {
                "verified"
            }
        } else {
            "notChecked"
        };
        out.data["probes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"subject":probe.subject(),"type":probe.kind,"status":status}));
    }
    let scope = if required.is_empty() && optional.is_empty() {
        "notRequested"
    } else if before != out.failures || !intact {
        "failed"
    } else {
        "passedRequestedChecks"
    };
    out.data["workflow"] = json!({"status":scope,"requiredTables":required,"optionalTables":optional,
        "missingRequired":absent_required,"missingOptional":absent_optional});
    Ok(())
}
impl Probe {
    fn validate(&self) -> Result<()> {
        let selector = match (
            &self.pointer,
            &self.field,
            &self.container,
            &self.key,
            &self.class,
        ) {
            (Some(pointer), None, None, None, None) => {
                (pointer.is_empty() || pointer.starts_with('/'))
                    && self.slot.is_none()
                    && self.schema_type.is_none()
            }
            (None, Some(field), Some(container), Some(key), None) => {
                [field, container, key].iter().all(|s| !s.is_empty())
            }
            (None, Some(field), None, None, Some(class)) => !field.is_empty() && !class.is_empty(),
            _ => false,
        };
        ensure!(
            selector,
            "探针 {} 必须选择 JSON pointer、索引记录字段或根记录字段之一",
            self.subject()
        );
        ensure!(
            matches!(
                self.kind.as_str(),
                "string" | "integer" | "number" | "boolean" | "object" | "array" | "null"
            ),
            "探针 {} 类型 {} 不受支持",
            self.subject(),
            self.kind
        );
        Ok(())
    }

    fn subject(&self) -> String {
        if let Some(ptr) = &self.pointer {
            return format!("{}:{ptr}", self.table);
        }
        let field = self.field.as_deref().unwrap_or("?");
        if let (Some(c), Some(k)) = (&self.container, &self.key) {
            return format!("{}/{c}/{k}/{field}", self.table);
        }
        format!(
            "{}/{}/{field}",
            self.table,
            self.class.as_deref().unwrap_or("?")
        )
    }

    fn run(&self, pkg: &Package) -> Result<()> {
        let t = pkg.table(&self.table).context("内容包未加载目标表")?;
        if let Some(ptr) = &self.pointer {
            let bytes = t.json().context("目标表不是 JSON")?;
            let value: Value = dtnext_json::from_slice(bytes)?;
            let field = value.pointer(ptr).context("JSON 路径不存在")?;
            let actual = match field {
                Value::Null => "null",
                Value::Bool(_) => "boolean",
                Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
                Value::Number(_) => "number",
                Value::String(_) => "string",
                Value::Array(_) => "array",
                Value::Object(_) => "object",
            };
            ensure!(
                actual == self.kind || (actual == "integer" && self.kind == "number"),
                "期望 JSON {}，实际 {actual}",
                self.kind
            );
            return Ok(());
        }
        ensure!(t.fbo().is_some(), "目标表不是 FBO");
        let field = self.field.as_deref().context("未选择字段")?;
        let row = if let (Some(container), Some(key)) = (&self.container, &self.key) {
            let def = t.containers.get(container).context("未登记索引容器")?;
            let class = def.class.as_deref().context("索引没有记录类")?;
            ensure!(pkg.class(class).is_some(), "schema 缺少索引类 {class}");
            if def.value_type.contains("__list_") {
                bail!("索引容器不是单记录形态：{}", def.value_type);
            }
            pkg.record(&self.table, container, key)
                .context("索引键不存在或记录无法解码")?
        } else {
            let class = self.class.as_deref().context("未选择根类")?;
            ensure!(pkg.class(class).is_some(), "schema 缺少根类 {class}");
            pkg.root_record(&self.table, class)
                .context("根记录无法解码")?
        };
        let def = pkg
            .class(row.class_name())
            .and_then(|class| class.field(field))
            .with_context(|| format!("{} 缺少 schema 字段 {field}", row.class_name()))?;
        ensure!(
            self.schema_type.as_ref().is_none_or(|ty| *ty == def.ty)
                && self.slot.is_none_or(|s| s == def.slot),
            "schema 字段实际为 {}，slot {}，与期望不符",
            def.ty,
            def.slot
        );
        let compatible = match self.kind.as_str() {
            "string" => def.kind == Kind::Str,
            "integer" => matches!(def.kind, Kind::Int(_)),
            "number" => matches!(def.kind, Kind::Int(_) | Kind::F32 | Kind::F64),
            "boolean" => def.kind == Kind::Bool,
            "object" => def.kind == Kind::Table,
            "array" => {
                matches!(
                    def.kind,
                    Kind::VecStr
                        | Kind::VecF32
                        | Kind::VecF64
                        | Kind::VecBool
                        | Kind::VecInt(_)
                        | Kind::VecTable
                ) || def.ty.starts_with("vec:list_")
            }
            _ => false,
        };
        ensure!(
            compatible,
            "期望 {}，schema 实际为 {}（slot {}）",
            self.kind,
            def.ty,
            def.slot
        );
        let readable = match def.kind {
            Kind::Str => row.str(field).is_some(),
            Kind::Int(_) => row.i64(field).is_some(),
            Kind::F32 => row.f32(field).is_some(),
            Kind::F64 => row.f64(field).is_some(),
            Kind::Bool => row.bool(field).is_some(),
            Kind::Table => row.table(field).is_some(),
            _ => row.list(field).is_some() || row.int_lists(field).is_some(),
        };
        ensure!(
            readable,
            "字段在此记录未写入或不能按 {} 读取；若允许缺省，请另选一个实际带该字段的代表键",
            def.ty
        );
        Ok(())
    }
}
