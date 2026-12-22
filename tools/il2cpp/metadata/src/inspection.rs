mod coverage {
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
}

mod diagnostics {
    //! 读取阶段处理无法切片的区段，本模块报告仍可加载的记录级问题。
    use anyhow::Result;
    use il2cpp_metadata::{Error, Metadata};
    use serde_json::{json, Value};

    pub fn error(err: &anyhow::Error) -> Value {
        let code = if let Some(e) = err.downcast_ref::<Error>() {
            match e {
                Error::Io { .. } => "IO",
                Error::UnsupportedVersion { .. } => "UNSUPPORTED_VERSION",
                Error::BadSanity { .. } | Error::ShortHeader { .. } | Error::TooSmall { .. } => {
                    "INVALID_HEADER"
                }
                Error::TypeTableSize { .. }
                | Error::MisalignedSection { .. }
                | Error::SectionOutOfBounds { .. } => "INVALID_SECTION",
                Error::BadMethodRange { .. } | Error::BadFieldRange { .. } => "INVALID_RANGE",
                Error::BadStringIndex { .. }
                | Error::UnterminatedString { .. }
                | Error::InvalidUtf8String { .. } => "INVALID_STRING",
                _ => "BINDING",
            }
        } else if err.is::<clap::Error>() {
            "ARGUMENT"
        } else if err.is::<std::io::Error>() {
            "IO"
        } else if err.is::<serde_json::Error>() {
            "INVALID_JSON"
        } else {
            "QUERY"
        };
        json!({"code":code,"message":dtnext_log::sanitize(&format!("{err:#}"))})
    }

    fn fits(start: i32, count: usize, len: usize) -> bool {
        count == 0
            || usize::try_from(start)
                .ok()
                .and_then(|s| s.checked_add(count))
                .is_some_and(|end| end <= len)
    }

    pub fn report(md: &Metadata, limit: usize, offset: usize, machine: bool) -> Result<()> {
        let mut items = Vec::new();
        let mut total = 0usize;
        let mut issue = |section: &str, index: usize, code: &str, field: &str| {
            if total >= offset && items.len() < limit {
                items.push(json!({"section":section,"index":index,"code":code,"field":field}));
            }
            total += 1;
        };
        for (i, s) in md.sections().iter().enumerate() {
            if s.size > 0
                && md.sections()[..i]
                    .iter()
                    .any(|prev| prev.size > 0 && prev.end() > s.offset && s.end() > prev.offset)
            {
                issue("header", i, "OVERLAP", s.name);
            }
        }
        let mut covered = vec![false; md.types().len()];
        for (i, img) in md.images().iter().enumerate() {
            if md.string(img.name_index).is_err() {
                issue("images", i, "INVALID_STRING", "name");
            }
            if md
                .assemblies()
                .get(img.assembly_index as usize)
                .is_none_or(|a| a.image_index as usize != i)
            {
                issue("images", i, "INVALID_OWNER", "assembly");
            }
            if img.type_count == 0 {
                continue;
            }
            if !fits(img.type_start, img.type_count as usize, covered.len()) {
                issue("images", i, "INVALID_RANGE", "types");
                continue;
            }
            let start = img.type_start as usize;
            let range = &mut covered[start..start + img.type_count as usize];
            if range.contains(&true) {
                issue("images", i, "OVERLAP", "types");
            }
            range.fill(true);
            let mut tokens = vec![false; range.len()];
            for (j, t) in md.types()[start..start + range.len()].iter().enumerate() {
                let row = (t.token & 0xffffff) as usize;
                if t.token >> 24 != 2
                    || row == 0
                    || row > tokens.len()
                    || std::mem::replace(&mut tokens[row - 1], true)
                {
                    issue("typeDefinitions", start + j, "INVALID_TOKEN", "token");
                }
            }
        }
        let slots = |section: &str| md.section_bytes(section).map_or(0, |s| s.len() / 4);
        let nested = slots("nestedTypes");
        let interfaces = slots("interfaces");
        for (i, t) in md.types().iter().enumerate() {
            if !covered[i] {
                issue("typeDefinitions", i, "MISSING_OWNER", "image");
            }
            if md.string(t.name_index).is_err() {
                issue("typeDefinitions", i, "INVALID_STRING", "name");
            }
            if md.string(t.namespace_index).is_err() {
                issue("typeDefinitions", i, "INVALID_STRING", "namespace");
            }
            for (field, start, count, len) in [
                ("events", t.event_start, t.event_count, md.events().len()),
                (
                    "properties",
                    t.property_start,
                    t.property_count,
                    md.properties().len(),
                ),
                (
                    "nestedTypes",
                    t.nested_types_start,
                    t.nested_type_count,
                    nested,
                ),
                (
                    "interfaces",
                    t.interfaces_start,
                    t.interfaces_count,
                    interfaces,
                ),
            ] {
                if !fits(start, count as usize, len) {
                    issue("typeDefinitions", i, "INVALID_RANGE", field);
                }
            }
            for (j, p) in md.properties_of(t).iter().enumerate() {
                for (field, slot) in [("get", p.get), ("set", p.set)] {
                    if slot != -1 && slot as usize >= t.method_count as usize {
                        issue(
                            "properties",
                            t.property_start as usize + j,
                            "INVALID_ACCESSOR",
                            field,
                        );
                    }
                }
            }
            for (j, e) in md.events_of(t).iter().enumerate() {
                for (field, slot) in [("add", e.add), ("remove", e.remove), ("raise", e.raise)] {
                    if slot != -1 && slot as usize >= t.method_count as usize {
                        issue(
                            "events",
                            t.event_start as usize + j,
                            "INVALID_ACCESSOR",
                            field,
                        );
                    }
                }
            }
        }
        for (i, m) in md.methods().iter().enumerate() {
            if !fits(
                m.parameter_start,
                m.parameter_count as usize,
                md.parameters().len(),
            ) {
                issue("methods", i, "INVALID_RANGE", "parameters");
            }
            if md.types().get(m.declaring_type as usize).is_none_or(|t| {
                i < t.method_start as usize
                    || i >= (t.method_start as usize).saturating_add(t.method_count as usize)
            }) {
                issue("methods", i, "INVALID_OWNER", "declaringType");
            }
        }
        macro_rules! names {
            ($table:ident) => {
                for (i, item) in md.$table().iter().enumerate() {
                    if md.string(item.name_index).is_err() {
                        issue(stringify!($table), i, "INVALID_STRING", "name");
                    }
                }
            };
        }
        names!(methods);
        names!(fields);
        names!(parameters);
        names!(events);
        names!(properties);
        for (i, g) in md.generic_containers().iter().enumerate() {
            if !fits(
                g.generic_parameter_start,
                g.type_argc as usize,
                md.generic_parameters().len(),
            ) {
                issue("genericContainers", i, "INVALID_RANGE", "parameters");
            }
        }
        for (i, g) in md.generic_parameters().iter().enumerate() {
            if !fits(
                g.constraints_start.into(),
                g.constraints_count as usize,
                slots("genericParameterConstraints"),
            ) {
                issue("genericParameters", i, "INVALID_RANGE", "constraints");
            }
        }
        if machine {
            println!(
                "{}",
                json!({"version":md.version(),"ok":total==0,"total":total,"items":items})
            );
        } else {
            for row in items {
                println!(
                    "{}[{}].{}  {}",
                    row["section"].as_str().unwrap_or(""),
                    row["index"],
                    row["field"].as_str().unwrap_or(""),
                    row["code"].as_str().unwrap_or("")
                );
            }
            println!("共 {total} 个问题");
        }
        Ok(())
    }
}

mod stats {
    use anyhow::{ensure, Context, Result};
    use il2cpp_metadata::{Metadata, TypeDef};
    use serde::Serialize;
    use std::{cmp::Reverse, collections::BTreeMap};

    #[derive(clap::Args)]
    pub struct Args {
        /// 按镜像分组，或在各镜像内按命名空间分组。
        #[arg(long, value_enum, default_value = "image")]
        by: By,
        /// 精确匹配镜像名（含 .dll 后缀）。
        #[arg(long)]
        image: Option<String>,
        /// 精确匹配命名空间，空字符串表示全局命名空间。
        #[arg(long)]
        namespace: Option<String>,
        /// 最多显示的组数，设为 0 只看合计。
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// 跳过前 N 组。
        #[arg(long, default_value_t = 0)]
        offset: usize,
    }

    #[derive(Clone, Copy, PartialEq, clap::ValueEnum, Serialize)]
    #[serde(rename_all = "lowercase")]
    enum By {
        Image,
        Namespace,
    }

    #[derive(Default, Serialize)]
    struct Counts {
        types: usize,
        fields: usize,
        methods: usize,
        parameters: usize,
        properties: usize,
        events: usize,
    }

    impl Counts {
        fn add_type(&mut self, md: &Metadata, ty: &TypeDef) -> Result<()> {
            let methods = md.methods_of(ty);
            ensure!(
                md.properties_of(ty).len() == usize::from(ty.property_count)
                    && md.events_of(ty).len() == usize::from(ty.event_count),
                "类型 {} 的属性或事件区间越界",
                md.type_full_name(ty)
            );
            for method in methods {
                let count = usize::from(method.parameter_count);
                ensure!(
                    md.parameters_of(method).len() == count,
                    "方法 {}::{} 的参数区间越界",
                    md.type_full_name(ty),
                    md.method_name(method)
                );
                self.parameters += count;
            }
            self.types += 1;
            self.fields += usize::from(ty.field_count);
            self.methods += methods.len();
            self.properties += usize::from(ty.property_count);
            self.events += usize::from(ty.event_count);
            Ok(())
        }

        fn add_group(&mut self, group: &Self) {
            self.types += group.types;
            self.fields += group.fields;
            self.methods += group.methods;
            self.parameters += group.parameters;
            self.properties += group.properties;
            self.events += group.events;
        }

        fn print(&self, label: &str) {
            println!(
                "{:>8} {:>9} {:>9} {:>10} {:>10} {:>8}  {}",
                self.types,
                self.fields,
                self.methods,
                self.parameters,
                self.properties,
                self.events,
                label
            );
        }
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Group<'a> {
        image_index: usize,
        image: &'a str,
        namespace: Option<&'a str>,
        #[serde(flatten)]
        counts: Counts,
    }

    pub(crate) fn image_types(md: &Metadata, image_index: usize) -> Result<&[TypeDef]> {
        let img = md
            .images()
            .get(image_index)
            .with_context(|| format!("镜像下标 {image_index} 越界"))?;
        if img.type_count == 0 {
            return Ok(&[]);
        }
        usize::try_from(img.type_start)
            .ok()
            .and_then(|start| md.types().get(start..))
            .and_then(|tail| tail.get(..img.type_count as usize))
            .with_context(|| {
                format!(
                    "镜像 [{image_index}] {} 的类型区间越界",
                    md.strings().get_lossy(img.name_index)
                )
            })
    }

    pub fn report(md: &Metadata, args: &Args, json: bool) -> Result<()> {
        let mut groups = Vec::new();
        let mut totals = Counts::default();
        let mut matched_image = false;
        for (image_index, img) in md.images().iter().enumerate() {
            let image = md.string(img.name_index)?;
            if args.image.as_deref().is_some_and(|name| image != name) {
                continue;
            }
            matched_image = true;
            let types = image_types(md, image_index)?;
            let mut buckets = BTreeMap::<Option<&str>, Counts>::new();
            if args.by == By::Image && args.namespace.is_none() {
                buckets.insert(None, Counts::default());
            }
            for ty in types {
                let ns = md.string(ty.namespace_index)?;
                if args.namespace.as_deref().is_some_and(|name| ns != name) {
                    continue;
                }
                let key = (args.by == By::Namespace).then_some(ns);
                buckets.entry(key).or_default().add_type(md, ty)?;
            }
            for (namespace, counts) in buckets {
                totals.add_group(&counts);
                groups.push(Group {
                    image_index,
                    image,
                    namespace,
                    counts,
                });
            }
        }
        if let Some(name) = &args.image {
            ensure!(matched_image, "找不到镜像 {name}");
        }
        groups.sort_by_key(|g| (Reverse(g.counts.types), g.image, g.namespace, g.image_index));
        let total = groups.len();
        let items =
            &groups[args.offset.min(total)..args.offset.saturating_add(args.limit).min(total)];
        if json {
            let result = serde_json::json!({
                "by": args.by, "total": total, "totals": totals, "items": items,
            });
            println!("{}", serde_json::to_string_pretty(&result)?);
            return Ok(());
        }
        println!(
            "{:>8} {:>9} {:>9} {:>10} {:>10} {:>8}  [#] image{}",
            "types",
            "fields",
            "methods",
            "parameters",
            "properties",
            "events",
            if args.by == By::Namespace {
                "  namespace"
            } else {
                ""
            }
        );
        for group in items {
            let mut label = format!("[{}] {}", group.image_index, group.image);
            if let Some(ns) = group.namespace {
                label.push_str("  ");
                label.push_str(if ns.is_empty() { "<global>" } else { ns });
            }
            group.counts.print(&label);
        }
        totals.print("合计");
        println!(
            "-- 共 {total} 组，显示 offset={} limit={}",
            args.offset, args.limit
        );
        Ok(())
    }
}
