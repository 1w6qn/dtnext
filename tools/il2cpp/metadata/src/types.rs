use super::dump::{FieldBinding, MethodBinding, TypeBinding};
use super::*;

pub(super) fn type_full_name(md: &Metadata, ty: &TypeDef) -> String {
    md.type_full_name(ty)
}

fn flags_text(ty: &TypeDef) -> String {
    let mut parts = Vec::new();
    if ty.is_interface() {
        parts.push("interface");
    }
    if ty.is_abstract() {
        parts.push("abstract");
    }
    if ty.is_sealed() {
        parts.push("sealed");
    }
    if ty.is_enum() {
        parts.push("enum");
    } else if ty.is_value_type() {
        parts.push("struct");
    } else {
        parts.push("class");
    }
    parts.join(" ")
}

pub(super) fn format_full_name(out: &mut String, namespace: &str, name: &str) {
    out.clear();
    if !namespace.is_empty() {
        out.push_str(namespace);
        out.push('.');
    }
    out.push_str(name);
}

pub(super) fn page_with_total<T>(
    items: impl Iterator<Item = T>,
    offset: usize,
    limit: usize,
) -> (Vec<T>, usize) {
    let mut page = Vec::new();
    let mut total = 0;
    for item in items {
        if total >= offset && page.len() < limit {
            page.push(item);
        }
        total += 1;
    }
    (page, total)
}

pub(super) fn types(
    md: &Metadata,
    candidates: &[TypeDef],
    namespace: Option<&str>,
    filter: Option<&str>,
    limit: usize,
    offset: usize,
    json: bool,
) -> Result<()> {
    let filter_lower = filter.map(|f| f.to_ascii_lowercase());
    let pool = md.strings();
    let mut full_name = String::new();
    let selected = candidates.iter().filter(|ty| {
        if namespace.is_none() && filter_lower.is_none() {
            return true;
        }
        let ns = pool.get_lossy_ref(ty.namespace_index);
        if namespace.is_some_and(|expected| ns != expected) {
            return false;
        }
        let Some(needle) = &filter_lower else {
            return true;
        };
        format_full_name(&mut full_name, &ns, &pool.get_lossy_ref(ty.name_index));
        contains_ignore_ascii_case(&full_name, needle)
    });
    let (page, total) = page_with_total(selected, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|ty| {
                serde_json::json!({
                    "index": index_of(md, ty),
                    "fullName": type_full_name(md, ty),
                    "namespace": md.strings().get_lossy(ty.namespace_index),
                    "name": md.type_name(ty),
                    "token": format!("{:#010x}", ty.token),
                    "fieldCount": ty.field_count,
                    "methodCount": ty.method_count,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    println!(
        "{:<8} {:<12} {:<9} {:<6} {:<6} name",
        "#", "token", "fields", "methods", "flags"
    );
    for ty in page {
        println!(
            "{:<8} {:<#12x} {:<9} {:<6} {:<6} {}",
            index_of(md, ty),
            ty.token,
            ty.field_count,
            ty.method_count,
            flags_text(ty),
            type_full_name(md, ty)
        );
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

pub(super) fn index_of(md: &Metadata, ty: &TypeDef) -> usize {
    // 类型定义在数组里连续存放，用指针差求下标即可；避免为展示再建一张反查表。
    let base = md.types().as_ptr() as usize;
    let cur = ty as *const TypeDef as usize;
    (cur - base) / std::mem::size_of::<TypeDef>()
}

pub(super) fn display_type(
    md: &Metadata,
    ty: &TypeDef,
    json: bool,
    view: Option<&RuntimeView<'_>>,
) -> Result<()> {
    let type_index = index_of(md, ty);
    // 提供了 DLL 就顺带解析：实例大小、字段偏移、字段/参数的类型名。
    let runtime = view.map(|view| {
        let sizes = view.type_sizes(type_index);
        let fields: Vec<_> = md
            .fields_of(ty)
            .iter()
            .enumerate()
            .map(|(j, f)| FieldBinding::resolve(view, md, ty, sizes, f, type_index, j))
            .collect();
        let methods: Vec<_> = md
            .methods_of(ty)
            .iter()
            .enumerate()
            .map(|(i, method)| {
                MethodBinding::resolve(view, md, method, ty.method_start as usize + i)
            })
            .collect();
        (
            sizes,
            fields,
            methods,
            TypeBinding::resolve(view, md, ty, sizes),
        )
    });

    if json {
        let fields: Vec<_> = md
            .fields_of(ty)
            .iter()
            .enumerate()
            .map(|(j, f)| {
                let extra = runtime.as_ref().map(|(_, fields, _, _)| &fields[j]);
                let mut doc = serde_json::json!({
                    "name": md.field_name(f),
                    "typeIndex": f.type_index,
                    "token": format!("{:#010x}", f.token),
                });
                if let Some(binding) = extra {
                    doc["offset"] = serde_json::json!(binding.offset);
                    doc["type"] = serde_json::json!(binding.name.type_name);
                    doc["layout"] = serde_json::json!(binding.layout);
                    if let Some(reason) = binding.name.type_error {
                        doc["typeError"] = serde_json::json!(reason);
                    }
                }
                doc
            })
            .collect();
        let methods: Vec<_> = md
            .methods_of(ty)
            .iter()
            .enumerate()
            .map(|(mi, m)| {
                let mut doc = serde_json::json!({
                    "name": md.method_name(m),
                    "returnTypeIndex": m.return_type,
                    "parameterCount": m.parameter_count,
                    "token": format!("{:#010x}", m.token),
                    "flags": format!("{:#06x}", m.flags),
                    "slot": m.slot,
                });
                if let Some(token) = m.return_parameter_token {
                    doc["returnParameterToken"] = serde_json::json!(format!("{token:#010x}"));
                }
                if let Some((_, _, methods, _)) = runtime.as_ref() {
                    let binding = &methods[mi];
                    doc["signature"] = serde_json::json!(binding.signature(md.method_name(m)));
                    doc["methodRva"] = serde_json::json!(binding.rva);
                    doc["unavailable"] = serde_json::json!(binding.unavailable);
                    doc["returnType"] = serde_json::json!(binding.return_type);
                    doc["parameters"] = serde_json::json!(binding.parameters);
                    if let Some(reason) = binding.return_type_error {
                        doc["returnTypeError"] = serde_json::json!(reason);
                    }
                } else {
                    let params: Vec<_> = md
                        .parameters_of(m)
                        .iter()
                        .map(|p| {
                            serde_json::json!({
                                "name": md.parameter_name(p),
                                "typeIndex": p.type_index,
                            })
                        })
                        .collect();
                    doc["parameters"] = serde_json::Value::Array(params);
                }
                doc
            })
            .collect();
        let properties: Vec<_> = md
            .properties_of(ty)
            .iter()
            .map(|p| {
                serde_json::json!({
                    "name": md.property_name(p),
                    "get": p.get,
                    "set": p.set,
                    "token": format!("{:#010x}", p.token),
                })
            })
            .collect();
        let events: Vec<_> = md
            .events_of(ty)
            .iter()
            .map(|e| {
                serde_json::json!({
                    "name": md.event_name(e),
                    "typeIndex": e.type_index,
                    "add": e.add,
                    "remove": e.remove,
                    "token": format!("{:#010x}", e.token),
                })
            })
            .collect();

        let mut doc = serde_json::json!({
            "index": type_index,
            "fullName": type_full_name(md, ty),
            "namespace": md.strings().get_lossy(ty.namespace_index),
            "name": md.type_name(ty),
            "token": format!("{:#010x}", ty.token),
            "flags": format!("{:#010x}", ty.flags),
            "kind": flags_text(ty),
            "parentTypeIndex": ty.parent_type_index,
            "byvalTypeIndex": ty.byval_type_index,
            "genericContainerIndex": ty.generic_container_index,
            "fields": fields,
            "methods": methods,
            "properties": properties,
            "events": events,
        });
        if let Some((sizes, bound_fields, _, binding)) = runtime.as_ref() {
            doc["binding"] = serde_json::json!(binding);
            doc["parent"] = serde_json::json!(binding.parent);
            doc["nativeSize"] = serde_json::json!(sizes.map(|s| s.native_size));
            doc["threadStaticFieldsSize"] =
                serde_json::json!(sizes.map(|s| s.thread_static_fields_size));
            doc["instanceSize"] = serde_json::json!(sizes.map(|s| s.instance_size));
            doc["staticFieldsSize"] = serde_json::json!(sizes.map(|s| s.static_fields_size));
            doc["runtimeOffsetsResolved"] =
                serde_json::json!(bound_fields.iter().all(|field| field.offset.is_some()));
        }
        println!("{}", serde_json::to_string_pretty(&doc)?);
        return Ok(());
    }

    println!("type      {}", type_full_name(md, ty));
    println!(
        "index     {}  token {:#010x}  flags {:#010x} ({})",
        type_index,
        ty.token,
        ty.flags,
        flags_text(ty)
    );
    match runtime
        .as_ref()
        .and_then(|(_, _, _, binding)| binding.parent)
    {
        Some(parent) if !parent.is_empty() => {
            println!("parent    {} → {}", ty.parent_type_index, parent)
        }
        _ => println!("parent    {}", ty.parent_type_index),
    }
    println!("byval     {}", ty.byval_type_index);
    if let Some((sizes, _, _, _)) = runtime.as_ref() {
        if let Some(sizes) = sizes {
            println!(
                "size      instance={} native={} static={} thread_static={}",
                sizes.instance_size,
                sizes.native_size,
                sizes.static_fields_size,
                sizes.thread_static_fields_size
            );
        }
    }
    println!();
    println!("fields ({})", ty.field_count);
    for (j, f) in md.fields_of(ty).iter().enumerate() {
        let (offset, resolved) = match runtime.as_ref() {
            Some((_, fields, _, _)) => (
                fields[j]
                    .offset
                    .map(|o| format!("{o:#06x}"))
                    .unwrap_or_else(|| "?".to_string()),
                fields[j].name.type_name.unwrap_or("<unresolved>"),
            ),
            None => ("?".to_string(), "?"),
        };
        let layout = runtime
            .as_ref()
            .map(|(_, fields, _, _)| {
                let check = fields[j].layout;
                format!(
                    " {:?} {:?} {}",
                    check.storage,
                    check.status,
                    check.reason.unwrap_or("")
                )
            })
            .unwrap_or_default();
        println!(
            "  {:<40} offset={:<8} {:<44} type_index={:<8} token={:#010x}{layout}",
            md.field_name(f),
            offset,
            resolved,
            f.type_index,
            f.token
        );
    }
    println!();
    println!("methods ({})", ty.method_count);
    for (mi, m) in md.methods_of(ty).iter().enumerate() {
        let sig = match runtime.as_ref() {
            Some((_, _, methods, _)) => methods[mi].signature(md.method_name(m)),
            None => {
                let params: Vec<String> = md
                    .parameters_of(m)
                    .iter()
                    .map(|p| format!("{}:type#{}", md.parameter_name(p), p.type_index))
                    .collect();
                format!("{}({})", md.method_name(m), params.join(", "))
            }
        };
        let rva = match runtime.as_ref() {
            Some((_, _, methods, _)) => methods[mi]
                .rva
                .map(|rva| format!("{rva:#x}"))
                .unwrap_or_else(|| format!("- ({})", methods[mi].unavailable.unwrap_or("unknown"))),
            None => "-".to_string(),
        };
        println!(
            "  {:<84} token={:#010x} slot={} rva={}",
            sig, m.token, m.slot, rva
        );
    }
    if ty.property_count > 0 {
        println!();
        println!("properties ({})", ty.property_count);
        for p in md.properties_of(ty) {
            println!(
                "  {:<40} get={:<8} set={:<8} token={:#010x}",
                md.property_name(p),
                p.get,
                p.set,
                p.token
            );
        }
    }
    if ty.event_count > 0 {
        println!();
        println!("events ({})", ty.event_count);
        for e in md.events_of(ty) {
            println!(
                "  {:<40} add={:<8} remove={:<8} token={:#010x}",
                md.event_name(e),
                e.add,
                e.remove,
                e.token
            );
        }
    }
    Ok(())
}
