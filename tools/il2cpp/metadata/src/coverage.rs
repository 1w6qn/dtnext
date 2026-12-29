use anyhow::{ensure, Context, Result};
use il2cpp_metadata::layout::{Status, Storage};
use il2cpp_metadata::{Metadata, RuntimeView};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Default, Serialize)]
struct Metric {
    total: usize,
    resolved: usize,
    reasons: BTreeMap<&'static str, usize>,
}

impl Metric {
    fn record<T>(&mut self, value: std::result::Result<T, &'static str>) {
        self.total += 1;
        match value {
            Ok(_) => self.resolved += 1,
            Err(reason) => *self.reasons.entry(reason).or_default() += 1,
        }
    }
}

struct Coverage {
    metrics: BTreeMap<&'static str, Metric>,
    images: Vec<ImageStatus>,
    storage: BTreeMap<Storage, usize>,
    layout: BTreeMap<Status, usize>,
    layout_reasons: BTreeMap<&'static str, usize>,
    examples: BTreeMap<&'static str, Vec<Value>>,
    validation: Vec<String>,
}

fn collect(md: &Metadata, view: &RuntimeView<'_>) -> Coverage {
    let mut matched = Metric::default();
    let mut images = Vec::new();
    for (index, image) in md.images().iter().enumerate() {
        let module = view.modules().iter().find(|m| m.image_index == Some(index));
        let status = module.ok_or(if view.code_registration().is_some() {
            "unmatched"
        } else {
            "registration_missing"
        });
        matched.record(status);
        images.push(ImageStatus {
            index,
            name: md.strings().get_lossy(image.name_index),
            slot: module.map(|m| m.slot),
            status: status
                .err()
                .or_else(|| module.and_then(|m| m.method_table_issue))
                .unwrap_or("matched")
                .to_owned(),
        });
    }
    // 类型会被大量字段和参数复用。只保留每个下标的解析结论，避免重复复制长类型名。
    let mut runtime_names = Metric::default();
    let names: Vec<_> = (0..view.registration().types_count)
        .map(|i| {
            let result = view.resolved_name_ref(md, i as i32).map(|_| ());
            runtime_names.record(result);
            result
        })
        .collect();
    let name = |index: i32| {
        names
            .get(index as usize)
            .copied()
            .unwrap_or(Err("invalid_type_index"))
    };
    let mut type_names = Metric::default();
    let mut sizes = Metric::default();
    let mut offsets = Metric::default();
    let mut field_types = Metric::default();
    let mut storage = BTreeMap::<Storage, usize>::new();
    let mut layout = BTreeMap::from([
        (Status::Verified, 0usize),
        (Status::Unavailable, 0),
        (Status::Invalid, 0),
        (Status::NotApplicable, 0),
    ]);
    let mut layout_reasons = BTreeMap::<&str, usize>::new();
    let mut examples = BTreeMap::<&str, Vec<serde_json::Value>>::new();
    let mut returns = Metric::default();
    let mut bodies = Metric::default();
    let mut parameters = Metric::default();
    for (i, ty) in md.types().iter().enumerate() {
        type_names.record(name(ty.byval_type_index));
        let size = view.type_sizes(i);
        sizes.record(size.ok_or("size_missing"));
        for (j, field) in md.fields_of(ty).iter().enumerate() {
            field_types.record(name(field.type_index));
            let offset = view.field_offset(i, j);
            offsets.record(offset.ok_or("offset_missing"));
            let check = view.field_layout(ty, size, field, offset);
            *storage.entry(check.storage).or_default() += 1;
            *layout.entry(check.status).or_default() += 1;
            if let Some(reason) = check.reason {
                *layout_reasons.entry(reason).or_default() += 1;
                let rows = examples.entry(reason).or_default();
                if rows.len() < 3 {
                    rows.push(serde_json::json!({
                    "typeIndex":i, "owner":md.type_full_name(ty), "field":md.field_name(field),
                    "offset":offset, "layout":check
                }));
                }
            }
        }
    }
    for (i, method) in md.methods().iter().enumerate() {
        returns.record(name(method.return_type));
        bodies.record(view.method_binding(md, i));
    }
    for parameter in md.parameters() {
        parameters.record(name(parameter.type_index));
    }
    let metrics = BTreeMap::from([
        ("images", matched),
        ("runtimeTypeNames", runtime_names),
        ("typeNames", type_names),
        ("typeSizes", sizes),
        ("fieldTypes", field_types),
        ("fieldOffsets", offsets),
        ("methodReturns", returns),
        ("methodBodies", bodies),
        ("parameterTypes", parameters),
    ]);
    let validation = md.validate();
    Coverage {
        metrics,
        images,
        storage,
        layout,
        layout_reasons,
        examples,
        validation,
    }
}

pub fn report(
    md: &Metadata,
    view: &RuntimeView<'_>,
    json: bool,
    baseline: Option<&Path>,
    profile: Option<&Path>,
) -> Result<()> {
    let members = profile
        .map(|path| check_members(path, md, view))
        .transpose()?;
    // 两个指纹都取自正在解析的原始字节，计算时可以并行统计绑定结果。
    let metadata = md.data();
    let dll = view.pe().data();
    let fingerprints = || Build {
        metadata_sha256: format!("{:x}", Sha256::digest(metadata)),
        dll_sha256: format!("{:x}", Sha256::digest(dll)),
    };
    let (build, coverage) = std::thread::scope(|scope| -> Result<_> {
        if !json && baseline.is_none() {
            return Ok((None, collect(md, view)));
        }
        let worker = std::thread::Builder::new().spawn_scoped(scope, fingerprints);
        let coverage = collect(md, view);
        let build = match worker {
            Ok(task) => task
                .join()
                .map_err(|_| anyhow::anyhow!("计算文件指纹失败"))?,
            Err(_) => fingerprints(),
        };
        Ok((Some(build), coverage))
    })?;
    let Coverage {
        metrics,
        images,
        storage,
        layout,
        layout_reasons,
        examples,
        validation,
    } = coverage;
    let comparison = baseline
        .zip(build.as_ref())
        .map(|(path, build)| compare(path, md.version(), build, &metrics, &images, &layout))
        .transpose()?;
    if json {
        let report = json!({
            "build":build, "comparison":comparison, "members":members,
            "version":md.version(), "validationIssues":validation, "metrics":metrics,
            "images":images, "moduleIssues":view.module_issues(),
            "fieldLayout":{"status":layout,"storage":storage,"reasons":layout_reasons,"examples":examples},
            "moduleSlots":view.code_registration().map(|reg| reg.code_gen_modules_count)
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("metadata v{}  结构问题 {}", md.version(), validation.len());
        if let Some(diff) = comparison {
            println!("基线差异 {}", serde_json::to_string_pretty(&diff)?);
        }
        if let Some(check) = members {
            println!("公开成员 {}", serde_json::to_string_pretty(&check)?);
        }
        for issue in validation {
            println!("  {issue}");
        }
        for (name, metric) in metrics {
            if metric.total == 0 {
                println!("{name:20} 无记录");
                continue;
            }
            println!(
                "{name:20} {:>8} / {:<8} {:.3}%",
                metric.resolved,
                metric.total,
                100.0 * metric.resolved as f64 / metric.total as f64
            );
            for (reason, count) in metric.reasons {
                println!("  {reason}  {count}");
            }
        }
        println!("字段存储区 {storage:?}");
        println!("字段范围核对 {layout:?}");
        for (reason, count) in layout_reasons {
            println!("  {reason}  {count}");
            for item in &examples[reason] {
                println!("    {item}");
            }
        }
        for issue in view.module_issues() {
            println!("slot {}  {}", issue.slot, issue.reason);
        }
        for image in images {
            println!(
                "image {}  {}  {}  slot={:?}",
                image.index, image.name, image.status, image.slot
            );
        }
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Build {
    metadata_sha256: String,
    dll_sha256: String,
}

#[derive(Deserialize, Serialize)]
struct ImageStatus {
    index: usize,
    name: String,
    slot: Option<u32>,
    status: String,
}

#[derive(Deserialize)]
struct Baseline {
    version: i32,
    build: Option<Build>,
    metrics: BTreeMap<String, Counts>,
    images: Vec<ImageStatus>,
    #[serde(rename = "fieldLayout")]
    field_layout: Option<PreviousLayout>,
}

#[derive(Deserialize)]
struct PreviousLayout {
    status: BTreeMap<Status, usize>,
}

#[derive(Deserialize)]
struct Counts {
    total: usize,
    resolved: usize,
    reasons: BTreeMap<String, usize>,
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = std::fs::read(path).with_context(|| format!("读取 {}", path.display()))?;
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .with_context(|| format!("解析 {}", path.display()))
}

fn compare(
    path: &Path,
    version: i32,
    build: &Build,
    metrics: &BTreeMap<&str, Metric>,
    images: &[ImageStatus],
    layout: &BTreeMap<Status, usize>,
) -> Result<Value> {
    let old: Baseline = read_json(path)?;
    ensure!(
        old.version == version,
        "基线 metadata v{} 与当前 v{version} 不一致",
        old.version
    );
    if let Some(build) = &old.build {
        for hash in [&build.metadata_sha256, &build.dll_sha256] {
            ensure!(
                hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                "基线文件指纹格式错误"
            );
        }
    }
    let mut changes = BTreeMap::new();
    for (&key, current) in metrics {
        let prior = old
            .metrics
            .get(key)
            .with_context(|| format!("基线缺少 {key}"))?;
        let sum = prior
            .reasons
            .values()
            .try_fold(prior.resolved, |sum, n| sum.checked_add(*n));
        ensure!(sum == Some(prior.total), "基线 {key} 计数不平衡");
        let resolved = current.resolved as i128 - prior.resolved as i128;
        let total = current.total as i128 - prior.total as i128;
        let mut reasons = BTreeMap::new();
        for reason in prior
            .reasons
            .keys()
            .map(String::as_str)
            .chain(current.reasons.keys().copied())
        {
            let change = current.reasons.get(reason).copied().unwrap_or_default() as i128
                - prior.reasons.get(reason).copied().unwrap_or_default() as i128;
            if change != 0 {
                reasons.insert(reason, change);
            }
        }
        if total != 0 || resolved != 0 || !reasons.is_empty() {
            changes.insert(
                key,
                json!({
                    "total": total, "resolved": resolved,
                    "unresolved": total - resolved, "reasons": reasons
                }),
            );
        }
    }
    ensure!(
        old.metrics["images"].total == old.images.len(),
        "基线镜像总数不一致"
    );
    fn by_name(rows: &[ImageStatus]) -> Result<BTreeMap<&str, &str>> {
        let mut result = BTreeMap::new();
        for row in rows {
            ensure!(
                result
                    .insert(row.name.as_str(), row.status.as_str())
                    .is_none(),
                "同名镜像无法唯一比较：{}",
                row.name
            );
        }
        Ok(result)
    }
    let before = by_name(&old.images)?;
    let after = by_name(images)?;
    let mut image_changes = BTreeMap::new();
    for name in before.keys().chain(after.keys()) {
        if before.get(name) != after.get(name) {
            image_changes.insert(
                name,
                json!({"before":before.get(name),"after":after.get(name)}),
            );
        }
    }
    let layout_delta = if let Some(prior) = old.field_layout {
        ensure!(
            prior
                .status
                .values()
                .try_fold(0usize, |sum, n| sum.checked_add(*n))
                == Some(old.metrics["fieldOffsets"].total),
            "基线字段布局总数不一致"
        );
        let mut delta = BTreeMap::new();
        for key in prior.status.keys().chain(layout.keys()) {
            let change = layout.get(key).copied().unwrap_or_default() as i128
                - prior.status.get(key).copied().unwrap_or_default() as i128;
            if change != 0 {
                delta.insert(*key, change);
            }
        }
        Some(delta)
    } else {
        None
    };
    let same_build = old.build.as_ref().map(|prior| {
        prior
            .metadata_sha256
            .eq_ignore_ascii_case(&build.metadata_sha256)
            && prior.dll_sha256.eq_ignore_ascii_case(&build.dll_sha256)
    });
    Ok(json!({
        "sameBuild": same_build, "baselineBuild": old.build,
        "metricDeltas": changes, "imageChanges": image_changes,
        "fieldLayoutDeltas": layout_delta
    }))
}

// 只核对清单中明确声明的公开实例字段或可读属性，不将类型同名或私有字段当作兼容。
fn check_members(path: &Path, md: &Metadata, view: &RuntimeView<'_>) -> Result<Value> {
    type Profile = BTreeMap<String, BTreeMap<String, Vec<String>>>;
    let groups: Profile = read_json(path)?;
    ensure!(!groups.is_empty(), "成员清单为空");
    let mut results = BTreeMap::new();
    for (group, types) in groups {
        ensure!(
            !group.trim().is_empty() && !types.is_empty(),
            "成员分组为空"
        );
        let mut issues = Vec::new();
        let mut total = 0;
        for (name, fields) in types {
            ensure!(
                !name.trim().is_empty() && !fields.is_empty(),
                "类型或成员列表为空"
            );
            let defs = md.find_types_exact(&name);
            let mut seen = BTreeSet::new();
            for member in &fields {
                ensure!(
                    !member.trim().is_empty() && seen.insert(member),
                    "空白或重复成员 {name}.{member}"
                );
                total += 1;
                let reason = match defs.as_slice() {
                    [] => "type_missing",
                    [ty] => {
                        let public_instance = |flags: u16| flags & 0x17 == 6;
                        let field =
                            md.fields_of(ty).iter().find(|f| md.field_name(f) == member);
                        let getter = md.methods_of(ty).iter().find(|m| {
                            m.parameter_count == 0
                                && md.method_name(m).strip_prefix("get_")
                                    == Some(member.as_str())
                        });
                        if getter.is_some_and(|m| public_instance(m.flags)) {
                            continue;
                        }
                        if let Some(f) = field {
                            match view.read_type(f.type_index as u32) {
                                Ok(t) if public_instance(t.attrs) => continue,
                                Ok(_) => "not_public_instance",
                                Err(_) => "type_unreadable",
                            }
                        } else if getter.is_some() {
                            "not_public_instance"
                        } else {
                            "member_missing"
                        }
                    }
                    _ => "ambiguous_type",
                };
                issues.push(json!({"type":name,"member":member,"reason":reason}));
            }
        }
        results.insert(
            group,
            json!({"total":total,"available":total-issues.len(),"issues":issues}),
        );
    }
    Ok(json!(results))
}
