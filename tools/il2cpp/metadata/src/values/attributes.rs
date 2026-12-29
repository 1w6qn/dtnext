use super::{compressed, fields, parameters, render, take, Target};
use crate::{contains_ignore_ascii_case, index_of, members::Query, stats::image_types};
use anyhow::{ensure, Context, Result};
use il2cpp_metadata::{Metadata, TypeDef};
use serde_json::json;
use std::collections::HashMap;

struct Group<'a> {
    image: &'a str,
    target: Target<'a>,
    index: usize,
    start: usize,
    end: usize,
    constructors: &'a [u8],
}

fn visit<'a>(md: &'a Metadata, ty: &'a TypeDef, mut emit: impl FnMut(Target<'a>)) {
    let owner = Some(ty);
    emit(Target::new(owner, "type", md.type_name(ty), ty.token));
    for (field, ..) in fields(md, ty) {
        emit(field);
    }
    for m in md.methods_of(ty) {
        emit(Target::new(owner, "method", md.method_name(m), m.token));
        if let Some(token) = m.return_parameter_token.filter(|&t| t != 0) {
            let mut target = Target::new(owner, "return", "return", token);
            target.method = Some(m);
            emit(target);
        }
    }
    for (param, ..) in parameters(md, ty) {
        emit(param);
    }
    for p in md.properties_of(ty) {
        emit(Target::new(owner, "property", md.property_name(p), p.token));
    }
    for e in md.events_of(ty) {
        emit(Target::new(owner, "event", md.event_name(e), e.token));
    }
}

fn groups<'a>(
    md: &'a Metadata,
    selected: Option<&'a TypeDef>,
    q: &Query,
) -> Result<Vec<Group<'a>>> {
    let mut ranges = md
        .section_bytes("attributeDataRange")
        .context("缺少 attributeDataRange")?;
    let data = md
        .section_bytes("attributeData")
        .context("缺少 attributeData")?;
    ensure!(
        ranges.len() % 8 == 0,
        "attributeDataRange 长度不是 8 的倍数"
    );
    let mut records = Vec::with_capacity(ranges.len() / 8);
    while !ranges.is_empty() {
        records.push((
            u32::from_le_bytes(take(&mut ranges)?),
            u32::from_le_bytes(take(&mut ranges)?) as usize,
        ));
    }
    let mut groups = Vec::new();
    for (i, img) in md.images().iter().enumerate() {
        let image = md
            .strings()
            .get_opt(img.name_index)
            .unwrap_or("<bad string>");
        if img.custom_attribute_count == 0
            || q.image.as_deref().is_some_and(|name| name != image)
        {
            continue;
        }
        let types = image_types(md, i)?;
        if selected.is_some_and(|t| !types.as_ptr_range().contains(&(t as *const _))) {
            continue;
        }
        let base = usize::try_from(img.custom_attribute_start).context("特性区间下标为负")?;
        // 整张表多出一条尾哨兵。相邻目标可位于不同镜像，token 则只在镜像内唯一。
        let range = records
            .get(base..)
            .and_then(|r| r.get(..=img.custom_attribute_count as usize))
            .with_context(|| format!("{image} 的特性目标区间越界或缺少尾哨兵"))?;
        let mut targets: HashMap<_, _> = range[..range.len() - 1]
            .iter()
            .map(|&(token, _)| (token, None))
            .collect();
        let mut add = |target: Target<'a>| {
            if let Some(slot) = targets.get_mut(&target.token) {
                *slot = Some(target);
            }
        };
        if let Some(ty) = selected {
            visit(md, ty, &mut add);
        } else {
            add(Target::new(None, "module", image, img.token));
            if let Some(asm) = md.assemblies().get(img.assembly_index as usize) {
                let name = md
                    .strings()
                    .get_opt(asm.name.name_index)
                    .unwrap_or("<bad string>");
                add(Target::new(None, "assembly", name, asm.token));
            }
            for ty in types {
                visit(md, ty, &mut add);
            }
        }
        for (slot, pair) in range.windows(2).enumerate() {
            let (token, start) = pair[0];
            let end = pair[1].1;
            let index = base + slot;
            let target = match targets[&token] {
                Some(t) => t,
                None if selected.is_some() => continue,
                None => Target::new(None, "unknown", "?", token),
            };
            let mut bytes = data
                .get(start..end)
                .with_context(|| format!("特性目标 {index} 数据区间越界"))?;
            let count = compressed(&mut bytes)
                .with_context(|| format!("特性目标 {index} 数量无效"))?
                as usize;
            ensure!(count <= bytes.len() / 4, "特性目标 {index} 的构造器表截断");
            groups.push(Group {
                image,
                target,
                index,
                start,
                end,
                constructors: &bytes[..count * 4],
            });
        }
    }
    Ok(groups)
}

pub(super) fn report(md: &Metadata, types: &[TypeDef], q: &Query, json: bool) -> Result<()> {
    let selected = if q.type_index.is_some() || q.of_type.is_some() {
        types.first()
    } else {
        None
    };
    let groups = groups(md, selected, q)?;
    let needle = q.needle();
    let rows = groups
        .iter()
        .flat_map(|g| {
            g.constructors
                .chunks_exact(4)
                .enumerate()
                .map(move |(position, b)| {
                    let index = u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize;
                    let method = md.methods().get(index);
                    let attr = method.and_then(|m| md.types().get(m.declaring_type as usize));
                    (g, position, index, method, attr)
                })
        })
        .filter(|(g, _, _, _, attr)| {
            g.target.matches(md, &needle)
                || attr.is_some_and(|ty| {
                    contains_ignore_ascii_case(&md.type_full_name(ty), &needle)
                })
        });
    render(q, json, rows, |(g, position, index, method, attr)| {
        let (mut row, label) = g.target.describe(md);
        let name = attr.map(|ty| md.type_full_name(ty));
        row["image"] = json!(g.image);
        row["attributeType"] = json!(name);
        row["attributeTypeIndex"] = json!(attr.map(|t| index_of(md, t)));
        row["constructorIndex"] = json!(index);
        row["constructor"] = json!(method.map(|m| md.method_name(m)));
        row["constructorToken"] = json!(method.map(|m| format!("{:#010x}", m.token)));
        row["attributePosition"] = json!(position);
        row["rangeIndex"] = json!(g.index);
        row["dataStart"] = json!(g.start);
        row["dataEnd"] = json!(g.end);
        if attr.is_none() {
            row["attributeError"] = json!("构造器下标或其声明类型越界");
        }
        (
            row,
            format!(
                "{} {label} [{} #{index}] attributeData[{}..{})",
                g.image,
                name.as_deref().unwrap_or("?"),
                g.start,
                g.end
            ),
        )
    })
}
