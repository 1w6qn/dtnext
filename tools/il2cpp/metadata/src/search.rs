use super::*;

pub(super) fn methods(md: &Metadata, args: &members::Query, json: bool) -> Result<()> {
    let (offset, limit) = (args.offset, args.limit);
    let needle = args.needle();
    let selected = args
        .types(md)?
        .iter()
        .flat_map(|ty| md.methods_of(ty).iter().map(move |item| (ty, item)))
        .filter(|(_, item)| contains_ignore_ascii_case(md.method_name(item), &needle));
    let (page, total) = page_with_total(selected, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|&(ty, method)| {
                serde_json::json!({
                    "declaringType": type_full_name(md, ty),
                    "name": md.method_name(method),
                    "token": format!("{:#010x}", method.token),
                    "parameterCount": method.parameter_count,
                    "returnTypeIndex": method.return_type,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    for (ty, method) in page {
        println!(
            "{:<52} {:<36} params={:<3} token={:#010x}",
            type_full_name(md, ty),
            md.method_name(method),
            method.parameter_count,
            method.token
        );
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

pub(super) fn fields(md: &Metadata, args: &members::Query, json: bool) -> Result<()> {
    let (offset, limit) = (args.offset, args.limit);
    let needle = args.needle();
    let selected = args
        .types(md)?
        .iter()
        .flat_map(|ty| md.fields_of(ty).iter().map(move |item| (ty, item)))
        .filter(|(_, item)| contains_ignore_ascii_case(md.field_name(item), &needle));
    let (page, total) = page_with_total(selected, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|&(ty, field)| {
                serde_json::json!({
                    "declaringType": type_full_name(md, ty),
                    "name": md.field_name(field),
                    "typeIndex": field.type_index,
                    "token": format!("{:#010x}", field.token),
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    for (ty, field) in page {
        println!(
            "{:<52} {:<36} type_index={:<8} token={:#010x}",
            type_full_name(md, ty),
            md.field_name(field),
            field.type_index,
            field.token
        );
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

/// 无分配的大小写不敏感子串判断（`needle` 必须已经是小写）。
pub(super) fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|window| {
        window
            .iter()
            .zip(needle)
            .all(|(a, b)| a.to_ascii_lowercase() == *b)
    })
}

// 一个类型可能出现在大量成员上。每个下标只匹配一次，只有当前页需要持有类型名。
type TypeHit = (usize, usize, String);

fn matching_page(
    md: &Metadata,
    view: &RuntimeView<'_>,
    members: impl Iterator<Item = (usize, usize, i32)>,
    contains: &str,
    offset: usize,
    limit: usize,
) -> (Vec<TypeHit>, usize) {
    let needle = contains.to_ascii_lowercase();
    let mut matches = vec![None; view.registration().types_count as usize];
    let name = |index| view.resolved_name_ref(md, index).unwrap_or("<unresolved>");
    let hits = members.filter(|&(_, _, index)| {
        if needle.is_empty() {
            return true;
        }
        match matches.get_mut(index as usize) {
            Some(slot) => {
                *slot.get_or_insert_with(|| contains_ignore_ascii_case(name(index), &needle))
            }
            None => contains_ignore_ascii_case("<unresolved>", &needle),
        }
    });
    let (page, total) = page_with_total(hits, offset, limit);
    let page = page
        .into_iter()
        .map(|(ti, mi, index)| (ti, mi, name(index).to_owned()))
        .collect();
    (page, total)
}

pub(super) fn find_fields(
    md: &Metadata,
    args: &members::Query,
    contains: &str,
    json: bool,
    view: Option<&RuntimeView<'_>>,
) -> Result<()> {
    let types = args.types(md)?;
    let (offset, limit) = (args.offset, args.limit);
    let needle = args.needle();
    let view = view.context("find-fields 需要 --dll 才能解析字段类型名")?;
    let members = types.iter().flat_map(|ty| {
        let ti = index_of(md, ty);
        md.fields_of(ty)
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                needle.is_empty() || contains_ignore_ascii_case(md.field_name(m), &needle)
            })
            .map(move |(mi, m)| (ti, mi, m.type_index))
    });
    let (page, total) = matching_page(md, view, members, contains, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|(ti, fi, resolved)| {
                let ty = &md.types()[*ti];
                let f = &md.fields_of(ty)[*fi];
                serde_json::json!({
                    "declaringType": type_full_name(md, ty),
                    "name": md.field_name(f),
                    "typeIndex": f.type_index,
                    "token": format!("{:#010x}", f.token),
                    "type": resolved,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    for (ti, fi, resolved) in page {
        let ty = &md.types()[ti];
        let f = &md.fields_of(ty)[fi];
        println!(
            "{:<52} {:<38} type={:<50} token={:#010x}",
            type_full_name(md, ty),
            md.field_name(f),
            resolved,
            f.token
        );
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

pub(super) fn find_returns(
    md: &Metadata,
    args: &members::Query,
    contains: &str,
    json: bool,
    view: Option<&RuntimeView<'_>>,
) -> Result<()> {
    let types = args.types(md)?;
    let (offset, limit) = (args.offset, args.limit);
    let needle = args.needle();
    let view = view.context("find-returns 需要 --dll 才能解析方法返回类型名")?;
    let members = types.iter().flat_map(|ty| {
        let ti = index_of(md, ty);
        md.methods_of(ty)
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                needle.is_empty() || contains_ignore_ascii_case(md.method_name(m), &needle)
            })
            .map(move |(mi, m)| (ti, mi, m.return_type))
    });
    let (page, total) = matching_page(md, view, members, contains, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|(ti, mi, resolved)| {
                let ty = &md.types()[*ti];
                let m = &md.methods_of(ty)[*mi];
                serde_json::json!({
                    "declaringType": type_full_name(md, ty),
                    "name": md.method_name(m),
                    "parameterCount": m.parameter_count,
                    "returnType": resolved,
                    "token": format!("{:#010x}", m.token),
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    for (ti, mi, resolved) in page {
        let ty = &md.types()[ti];
        let m = &md.methods_of(ty)[mi];
        println!(
            "{:<52} {:<44} params={:<2} returns={:<50} token={:#010x}",
            type_full_name(md, ty),
            md.method_name(m),
            m.parameter_count,
            resolved,
            m.token
        );
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}

pub(super) fn strings(
    md: &Metadata,
    filter: Option<&str>,
    limit: usize,
    offset: usize,
    json: bool,
) -> Result<()> {
    let needle = filter.map(|f| f.to_ascii_lowercase());
    let pool = md.strings();
    let selected = pool.iter().filter(|(_, text)| {
        needle
            .as_deref()
            .is_none_or(|n| contains_ignore_ascii_case(text, n))
    });
    let (page, total) = page_with_total(selected, offset, limit);

    if json {
        let rows: Vec<_> = page
            .iter()
            .map(|(idx, s)| serde_json::json!({ "index": idx, "value": s }))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "total": total, "items": rows }))?
        );
        return Ok(());
    }
    for (idx, s) in page {
        println!("{:#010x}  {s}", idx);
    }
    println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    Ok(())
}
