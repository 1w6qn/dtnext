use super::*;

/// 进程内桥要用的 il2cpp C API（名字, 用途）；缺失任何一项都意味着注入后无法工作。
const IL2CPP_API: &[(&str, &str)] = &[
    ("il2cpp_domain_get", "取当前 AppDomain"),
    ("il2cpp_domain_assembly_open", "按名字打开程序集"),
    ("il2cpp_assembly_get_image", "程序集 → 镜像"),
    ("il2cpp_image_get_name", "镜像名"),
    ("il2cpp_image_get_class_count", "镜像类型数"),
    ("il2cpp_image_get_class", "镜像按下标取类型"),
    (
        "il2cpp_class_from_name",
        "镜像 + 命名空间 + 名字 → Il2CppClass*",
    ),
    ("il2cpp_class_get_name", "类型名"),
    ("il2cpp_class_get_namespace", "命名空间"),
    ("il2cpp_class_get_type", "Il2CppClass* → Il2CppType*"),
    (
        "il2cpp_class_from_type",
        "Il2CppType* → Il2CppClass*（引用与值类型都适用）",
    ),
    (
        "il2cpp_class_value_size",
        "值类型实例大小（结构体按块读写时用）",
    ),
    (
        "il2cpp_class_is_valuetype",
        "类是否为值类型（区分泛型实例是引用还是结构）",
    ),
    ("il2cpp_class_get_field_from_name", "按名字取字段"),
    ("il2cpp_class_get_fields", "枚举字段"),
    ("il2cpp_class_get_method_from_name", "按名字取方法"),
    ("il2cpp_class_get_methods", "枚举方法"),
    ("il2cpp_field_get_offset", "字段偏移"),
    ("il2cpp_field_get_name", "字段名"),
    ("il2cpp_field_get_type", "字段类型"),
    ("il2cpp_field_get_value", "读实例字段"),
    ("il2cpp_field_set_value", "写实例字段"),
    ("il2cpp_field_static_get_value", "读静态字段"),
    ("il2cpp_field_static_set_value", "写静态字段"),
    ("il2cpp_runtime_invoke", "调用托管方法"),
    ("il2cpp_thread_attach", "把线程挂到 IL2CPP 域"),
    ("il2cpp_string_new", "创建 System.String"),
    ("il2cpp_string_chars", "取字符串内容"),
    ("il2cpp_object_new", "按类型创建对象"),
    (
        "il2cpp_object_unbox",
        "装箱对象 → 值数据指针（解值类型返回值用）",
    ),
    ("il2cpp_array_new", "创建数组"),
    ("il2cpp_type_get_name", "类型名字符串"),
    ("il2cpp_method_get_param_count", "参数个数"),
    (
        "il2cpp_method_get_return_type",
        "返回值类型（进程内桥用它区分引用/值类型返回）",
    ),
    ("il2cpp_method_get_param", "参数类型"),
];

pub(super) fn exports_command(cli: Cli) -> Result<()> {
    let dll = cli
        .dll
        .clone()
        .context("exports / api 需要 --dll <GameAssembly.dll>")?;
    let pe = PeFile::open(&dll).with_context(|| format!("解析 {}", dll.display()))?;
    let exports = pe
        .exports()
        .with_context(|| format!("读取 {} 导出表", dll.display()))?;

    match &cli.command {
        Command::Exports {
            filter,
            limit,
            offset,
        } => {
            let needle = filter.as_deref().map(str::to_ascii_lowercase);
            let matched: Vec<_> = exports
                .iter()
                .filter(|e| {
                    needle.as_ref().is_none_or(|n| {
                        e.name.to_ascii_lowercase().contains(n)
                            || e.forwarder
                                .as_deref()
                                .is_some_and(|f| f.to_ascii_lowercase().contains(n))
                    })
                })
                .collect();
            if cli.json {
                let page: Vec<_> = matched.iter().skip(*offset).take(*limit).collect();
                println!("{}", serde_json::to_string_pretty(&page)?);
            } else {
                let named = exports.iter().filter(|e| !e.name.is_empty()).count();
                println!(
                    "{}：{} 个导出（{} 个有名字），过滤后 {} 个",
                    dll.display(),
                    exports.len(),
                    named,
                    matched.len()
                );
                for export in matched.iter().skip(*offset).take(*limit) {
                    let forwarder = export
                        .forwarder
                        .as_deref()
                        .map(|f| format!(" -> {f}"))
                        .unwrap_or_default();
                    println!(
                        "#{:<5} rva {:#010x}  {}{}",
                        export.ordinal, export.rva, export.name, forwarder
                    );
                }
            }
        }
        Command::Api => {
            let mut missing = Vec::new();
            let mut items = Vec::new();
            for (name, purpose) in IL2CPP_API {
                let rva = exports.iter().find(|e| e.name == *name).map(|e| e.rva);
                if rva.is_none() {
                    missing.push(*name);
                }
                if cli.json {
                    items.push(serde_json::json!({"name":name, "purpose":purpose, "rva":rva}));
                } else if let Some(rva) = rva {
                    println!("ok    {name:<34} rva {rva:#010x}  {purpose}");
                } else {
                    println!("缺失  {name:<34}                {purpose}");
                }
            }
            let total = IL2CPP_API.len();
            let resolved = total - missing.len();
            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({"total":total, "resolved":resolved, "missing":missing, "items":items})
                );
            } else {
                println!("\n{resolved}/{total} 个 API 可解析");
            }
            if !missing.is_empty() {
                bail!("缺少 {} 个 API：{}", missing.len(), missing.join(", "));
            }
        }
        _ => unreachable!("只在 Exports / Api 时调用"),
    }
    Ok(())
}

pub(super) fn registrations(session: &session::Session<'_>, json: bool) -> Result<()> {
    let dll = session
        .dll
        .context("registrations 需要 --dll <GameAssembly.dll>")?;
    let view = session.view()?.context("缺少 DLL")?;
    let pe = view.pe();
    let reg = view.registration();

    if json {
        let mut data = serde_json::to_value(&reg)?;
        data["codeRegistration"] = serde_json::to_value(view.code_registration())?;
        data["modules"] = serde_json::to_value(view.modules())?;
        data["moduleIssues"] = serde_json::to_value(view.module_issues())?;
        println!("{}", serde_json::to_string_pretty(&data)?);
        return Ok(());
    }

    println!("dll              {}", dll.display());
    println!("image base       {:#x}", pe.image_base());
    println!("pointer size     {}", pe.pointer_size());
    println!(
        "registration     file+{:#x}  rva {:#x}",
        reg.file_offset, reg.rva
    );
    println!();
    println!("typesCount       {}", reg.types_count);
    println!(
        "types            {:#x}（{}）",
        reg.types_rva,
        if reg.types_are_pointers {
            "指针数组"
        } else {
            "内联结构"
        }
    );
    println!("fieldOffsetsCount {}", reg.field_offsets_count);
    println!("fieldOffsets     {:#x}", reg.field_offsets_rva);
    println!("typeDefSizesCount {}", reg.type_definition_sizes_count);
    println!("typeDefSizes     {:#x}", reg.type_definition_sizes_rva);
    println!(
        "genericClasses   {} @ {:#x?}",
        reg.generic_classes_count, reg.generic_classes_rva
    );
    println!(
        "genericInsts     {} @ {:#x?}",
        reg.generic_insts_count, reg.generic_insts_rva
    );
    println!(
        "genericMethods   {} @ {:#x?}",
        reg.generic_method_table_count, reg.generic_method_table_rva
    );
    println!(
        "methodSpecs      {} @ {:#x?}",
        reg.method_specs_count, reg.method_specs_rva
    );
    println!(
        "metadataUsages   {} @ {:#x?}",
        reg.metadata_usages_count, reg.metadata_usages_rva
    );

    match view.code_registration() {
        Some(code) => {
            println!();
            println!(
                "codeRegistration  file+{:#x}  rva {:#x}",
                code.file_offset, code.rva
            );
            println!("codeGenModulesCount {}", code.code_gen_modules_count);
            println!("codeGenModules    {:#x}", code.code_gen_modules_rva);
            println!(
                "invokerPointers   {} @ {:#x}",
                code.invoker_pointers_count, code.invoker_pointers_rva
            );
            println!("reversePInvoke    {}", code.reverse_pinvoke_wrapper_count);
            println!("genericMethodPtrs {}", code.generic_method_pointers_count);
            println!("interopData       {}", code.interop_data_count);
            println!("modules           {}", view.modules().len());
            for issue in view.module_issues() {
                println!("  slot {}: {}", issue.slot, issue.reason);
            }
            for module in view.modules() {
                println!(
                    "  [{:2}] {:<42} slot={} image={:?} methods={:<6} rva={:#x}",
                    module.index,
                    module.name,
                    module.slot,
                    module.image_index,
                    module.method_pointer_count,
                    module.rva
                );
            }
        }
        None => println!("codeRegistration  未找到"),
    }
    Ok(())
}

pub(super) fn info(md: &Metadata, json: bool) -> Result<()> {
    let summary = md.summary();
    if json {
        let mut data = serde_json::to_value(&summary)?;
        data["validationIssues"] = serde_json::to_value(md.validate())?;
        println!("{}", serde_json::to_string_pretty(&data)?);
        return Ok(());
    }
    println!("version          {}", summary.version);
    println!("file size        {} bytes", summary.file_size);
    println!("header size      {} bytes", summary.header_size);
    println!("sections         {}", md.sections().len());
    println!("images           {}", summary.images);
    println!("assemblies       {}", summary.assemblies);
    println!("types            {}", summary.types);
    println!("methods          {}", summary.methods);
    println!("fields           {}", summary.fields);
    println!("parameters       {}", summary.parameters);
    println!("properties       {}", summary.properties);
    println!("events           {}", summary.events);
    println!("generic containers {}", summary.generic_containers);
    println!("generic parameters {}", summary.generic_parameters);
    println!("string pool      {} bytes", summary.string_pool_bytes);
    let issues = md.validate();
    if issues.is_empty() {
        println!("validate         ok");
    } else {
        println!("validate         {} 个问题", issues.len());
        for issue in issues {
            println!("  - {issue}");
        }
    }
    Ok(())
}

pub(super) fn sections(md: &Metadata, json: bool) -> Result<()> {
    let total = md.data().len();
    if json {
        let rows: Vec<_> = md
            .sections()
            .iter()
            .map(|s| {
                serde_json::json!({ "name": s.name, "offset": s.offset, "size": s.size, "end": s.end() })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    println!(
        "{:<44} {:>10} {:>10} {:>10} {:>7}",
        "section", "offset", "size", "end", "pct"
    );
    for s in md.sections() {
        println!(
            "{:<44} {:>10} {:>10} {:>10} {:>6.1}%",
            s.name,
            s.offset,
            s.size,
            s.end(),
            s.size as f64 * 100.0 / total.max(1) as f64
        );
    }
    Ok(())
}

pub(super) fn images(md: &Metadata, json: bool) -> Result<()> {
    if json {
        let rows: Vec<_> = md
            .images()
            .iter()
            .enumerate()
            .map(|(i, img)| {
                let asm = usize::try_from(img.assembly_index)
                    .ok()
                    .and_then(|idx| md.assemblies().get(idx))
                    .map(|asm| md.assembly_name(asm));
                serde_json::json!({
                    "index": i,
                    "name": md.strings().get_lossy(img.name_index),
                    "assembly": asm,
                    "assemblyIndex": img.assembly_index,
                    "typeStart": img.type_start,
                    "typeCount": img.type_count,
                    "entryPoint": img.entry_point_index,
                    "token": format!("{:#010x}", img.token),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    println!(
        "{:>4} {:<40} {:<34} {:>8} {:>9} {:>10}",
        "#", "image", "assembly", "types", "typeStart", "token"
    );
    for (i, img) in md.images().iter().enumerate() {
        let name = md.strings().get_lossy(img.name_index);
        let asm = usize::try_from(img.assembly_index)
            .ok()
            .and_then(|idx| md.assemblies().get(idx))
            .map(|a| md.assembly_name(a))
            .unwrap_or_else(|| "-".to_string());
        println!(
            "{:>4} {:<40} {:<34} {:>8} {:>9} {:>#10x}",
            i, name, asm, img.type_count, img.type_start, img.token
        );
    }
    Ok(())
}
