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
