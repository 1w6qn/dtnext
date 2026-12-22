//! IL2CPP v29/31 默认值与特性声明。数据下标均相对于各自的 blob 区段。
mod attributes {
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
}
mod defaults {
    use super::{compressed, fields, parameters, render, take};
    use crate::members::Query;
    use anyhow::{bail, ensure, Context, Result};
    use il2cpp_metadata::{registry::type_kind as k, Metadata, RuntimeView, TypeDef};
    use serde_json::{json, Value};
    use std::collections::HashMap;

    const HAS_FIELD_RVA: u16 = 0x0100;

    #[derive(Clone, Copy)]
    struct DefaultValue {
        type_index: i32,
        offset: i32,
    }

    fn table(md: &Metadata, name: &str, count: usize) -> Result<HashMap<usize, DefaultValue>> {
        let bytes = md
            .section_bytes(name)
            .with_context(|| format!("缺少 {name}"))?;
        ensure!(bytes.len() % 12 == 0, "{name} 长度不是 12 的倍数");
        let mut values = HashMap::new();
        for mut r in bytes.chunks_exact(12) {
            let index = u32::from_le_bytes(take(&mut r)?) as usize;
            ensure!(index < count, "{name} 目标下标 {index} 越界");
            let value = DefaultValue {
                type_index: i32::from_le_bytes(take(&mut r)?),
                offset: i32::from_le_bytes(take(&mut r)?),
            };
            ensure!(
                values.insert(index, value).is_none(),
                "{name} 目标下标 {index} 重复"
            );
        }
        Ok(values)
    }

    // 默认值表保存的是编码所用类型。对枚举它通常是底层整数，与字段声明类型不同。
    fn primitives(md: &Metadata) -> HashMap<i32, u8> {
        md.types()
            .iter()
            .filter_map(|ty| {
                if ty.byval_type_index < 0
                    || md.strings().get_opt(ty.namespace_index) != Some("System")
                {
                    return None;
                }
                let kind = match md.type_name(ty) {
                    "Boolean" => k::BOOLEAN,
                    "Char" => k::CHAR,
                    "SByte" => k::I1,
                    "Byte" => k::U1,
                    "Int16" => k::I2,
                    "UInt16" => k::U2,
                    "Int32" => k::I4,
                    "UInt32" => k::U4,
                    "Int64" => k::I8,
                    "UInt64" => k::U8,
                    "Single" => k::R4,
                    "Double" => k::R8,
                    "String" => k::STRING,
                    _ => return None,
                };
                Some((ty.byval_type_index, kind))
            })
            .collect()
    }

    fn signed(data: &mut &[u8]) -> Result<i32> {
        let n = compressed(data)?;
        Ok((n >> 1) as i32 ^ -((n & 1) as i32))
    }

    fn decode(kind: u8, mut data: &[u8]) -> Result<Value> {
        Ok(match kind {
            k::BOOLEAN => json!(take::<1>(&mut data)?[0] != 0),
            k::I1 => json!(i8::from_le_bytes(take(&mut data)?)),
            k::U1 => json!(u8::from_le_bytes(take(&mut data)?)),
            k::I2 => json!(i16::from_le_bytes(take(&mut data)?)),
            // char 是单个 UTF-16 码元，可为孤立的代理项。
            k::U2 | k::CHAR => json!(u16::from_le_bytes(take(&mut data)?)),
            k::I4 => json!(signed(&mut data)?),
            k::U4 => json!(compressed(&mut data)?),
            k::I8 => json!(i64::from_le_bytes(take(&mut data)?)),
            k::U8 => json!(u64::from_le_bytes(take(&mut data)?)),
            k::R4 => {
                let x = f32::from_le_bytes(take(&mut data)?);
                if x.is_finite() {
                    json!(x)
                } else {
                    json!(x.to_string())
                }
            }
            k::R8 => {
                let x = f64::from_le_bytes(take(&mut data)?);
                if x.is_finite() {
                    json!(x)
                } else {
                    json!(x.to_string())
                }
            }
            k::STRING => {
                let len = signed(&mut data)?;
                if len == -1 {
                    return Ok(Value::Null);
                }
                let bytes = data
                    .get(..usize::try_from(len).context("字符串长度为负")?)
                    .context("字符串截断")?;
                json!(std::str::from_utf8(bytes).context("无效 UTF-8 字符串")?)
            }
            _ => bail!("不支持的常量类型 {kind:#04x}"),
        })
    }

    pub(super) fn report(
        md: &Metadata,
        view: Option<&RuntimeView<'_>>,
        types: &[TypeDef],
        q: &Query,
        enums: bool,
        json: bool,
    ) -> Result<()> {
        let field_values = table(md, "fieldDefaultValues", md.fields().len())?;
        let param_values = table(md, "parameterDefaultValues", md.parameters().len())?;
        let data = md
            .section_bytes("fieldAndParameterDefaultValueData")
            .context("缺少默认值数据")?;
        // 字段和参数共用区段，允许共享下标。限制读取到下一个不同下标，避免损坏的长度跨记录。
        let mut bounds: Vec<_> = field_values
            .values()
            .chain(param_values.values())
            .filter_map(|r| usize::try_from(r.offset).ok())
            .filter(|&offset| offset < data.len())
            .collect();
        bounds.push(data.len());
        bounds.sort_unstable();
        let kinds = primitives(md);
        let needle = q.needle();
        let rows = types
            .iter()
            .filter(|ty| !enums || ty.is_enum())
            .flat_map(|ty| {
                let fs = fields(md, ty).filter_map(|(target, index, decl)| {
                    let default = field_values.get(&index);
                    if (enums && target.name != "value__") || (!enums && default.is_some()) {
                        Some((target, index, decl, default))
                    } else {
                        None
                    }
                });
                let ps = parameters(md, ty)
                    .take(if enums { 0 } else { usize::MAX })
                    .filter_map(|(target, index, decl)| {
                        Some((target, index, decl, Some(param_values.get(&index)?)))
                    });
                fs.chain(ps)
            })
            .filter(|(target, ..)| target.matches(md, &needle));

        render(q, json, rows, |(target, index, decl, default)| {
            let (mut row, label) = target.describe(md);
            let value_index = default.map(|r| r.type_index);
            let kind = value_index.and_then(|i| {
                if let Some(v) = view {
                    v.read_type(i.try_into().ok()?).ok().map(|t| t.kind)
                } else {
                    kinds.get(&i).copied()
                }
            });
            let name = kind.and_then(k::name);
            row["index"] = json!(index);
            row["typeIndex"] = json!(decl);
            row["valueTypeIndex"] = json!(value_index);
            row["valueType"] = json!(name);
            row["dataIndex"] = json!(default.map(|r| r.offset));
            if let Some(view) = view {
                row["type"] = json!(view.resolved_name_ref(md, decl).ok());
            }
            let read = || -> Result<Value> {
                let r = default.context("缺少枚举常量记录")?;
                // HasFieldRVA 也会引用默认值表，但对应原始初始化字节，不能按压缩整数读。
                if target.kind == "field" {
                    if let Some(v) = view {
                        let field = v.read_type(decl.try_into()?).context("无法读取字段标志")?;
                        ensure!(
                            field.attrs & HAS_FIELD_RVA == 0,
                            "HasFieldRVA 原始初始化数据"
                        );
                    } else if target.owner.is_some_and(|ty| {
                        md.type_name(ty)
                            .starts_with("<PrivateImplementationDetails>")
                    }) {
                        bail!("编译器生成的初始化字段，需 --dll 确认 HasFieldRVA");
                    }
                }
                if r.offset == -1 {
                    return Ok(Value::Null);
                }
                let start = usize::try_from(r.offset).context("默认值下标为负")?;
                let end = *bounds
                    .get(bounds.partition_point(|&n| n <= start))
                    .context("默认值下标越界")?;
                decode(kind.context("无法确定编码类型")?, &data[start..end])
            };
            let text = match read() {
                Ok(value) => {
                    let text = value.to_string();
                    row["value"] = value;
                    text
                }
                Err(err) => {
                    row["value"] = Value::Null;
                    row["valueError"] = json!(err.to_string());
                    format!("? ({err})")
                }
            };
            (row, format!("{label} = {text} ({})", name.unwrap_or("?")))
        })
    }
}

use crate::{contains_ignore_ascii_case, index_of, members::Query, page_with_total};
use anyhow::{bail, Context, Result};
use il2cpp_metadata::{Metadata, MethodDef, RuntimeView, TypeDef};
use serde_json::{json, Value};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    query: Query,
}

pub enum Kind {
    Enums,
    Defaults,
    Attributes,
}

pub fn report(
    md: &Metadata,
    view: Option<&RuntimeView<'_>>,
    args: &Args,
    kind: Kind,
    json: bool,
) -> Result<()> {
    let q = &args.query;
    let types = q.types(md)?;
    match kind {
        Kind::Attributes => attributes::report(md, types, q, json),
        Kind::Enums | Kind::Defaults => {
            defaults::report(md, view, types, q, matches!(kind, Kind::Enums), json)
        }
    }
}

fn render<T>(
    q: &Query,
    json: bool,
    rows: impl Iterator<Item = T>,
    describe: impl Fn(T) -> (Value, String),
) -> Result<()> {
    let (page, total) = page_with_total(rows, q.offset, q.limit);
    if json {
        let items: Vec<_> = page.into_iter().map(|item| describe(item).0).collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "total":total, "items":items }))?
        );
    } else {
        for row in page {
            println!("{}", describe(row).1);
        }
        println!(
            "-- 共 {total} 个匹配，显示 offset={} limit={}",
            q.offset, q.limit
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Target<'a> {
    owner: Option<&'a TypeDef>,
    kind: &'static str,
    name: &'a str,
    token: u32,
    method: Option<&'a MethodDef>,
    position: Option<usize>,
}

impl<'a> Target<'a> {
    fn new(owner: Option<&'a TypeDef>, kind: &'static str, name: &'a str, token: u32) -> Self {
        Self {
            owner,
            kind,
            name,
            token,
            method: None,
            position: None,
        }
    }

    fn matches(&self, md: &Metadata, needle: &str) -> bool {
        contains_ignore_ascii_case(self.name, needle)
            || self
                .method
                .is_some_and(|m| contains_ignore_ascii_case(md.method_name(m), needle))
            || self
                .owner
                .is_some_and(|t| contains_ignore_ascii_case(&md.type_full_name(t), needle))
    }

    fn describe(&self, md: &Metadata) -> (Value, String) {
        let owner = self.owner.map(|ty| md.type_full_name(ty));
        let mut row = json!({
            "kind":self.kind, "name":self.name, "token":format!("{:#010x}",self.token),
            "declaringType":owner, "declaringTypeIndex":self.owner.map(|ty| index_of(md,ty)),
        });
        let mut label = match owner {
            Some(name) if self.kind == "type" => name,
            Some(name) => format!("{name}::{}", self.name),
            None => self.name.to_owned(),
        };
        if let Some(m) = self.method {
            let method = md.method_name(m);
            row["method"] = json!(method);
            row["methodToken"] = json!(format!("{:#010x}", m.token));
            row["position"] = json!(self.position);
            label = format!(
                "{}::{method} ({:#010x}) {}",
                row["declaringType"].as_str().unwrap_or_default(),
                m.token,
                self.name
            );
        }
        (row, format!("{} {:#010x} {label}", self.kind, self.token))
    }
}

fn fields<'a>(md: &'a Metadata, ty: &'a TypeDef) -> impl Iterator<Item = (Target<'a>, usize, i32)> {
    md.fields_of(ty).iter().enumerate().map(move |(slot, f)| {
        (
            Target::new(Some(ty), "field", md.field_name(f), f.token),
            ty.field_start as usize + slot,
            f.type_index,
        )
    })
}

fn parameters<'a>(
    md: &'a Metadata,
    ty: &'a TypeDef,
) -> impl Iterator<Item = (Target<'a>, usize, i32)> {
    md.methods_of(ty).iter().flat_map(move |m| {
        md.parameters_of(m)
            .iter()
            .enumerate()
            .map(move |(position, p)| {
                let mut target = Target::new(Some(ty), "parameter", md.parameter_name(p), p.token);
                target.method = Some(m);
                target.position = Some(position);
                (target, m.parameter_start as usize + position, p.type_index)
            })
    })
}

fn take<const N: usize>(data: &mut &[u8]) -> Result<[u8; N]> {
    let (value, rest) = data.split_first_chunk().context("数据截断")?;
    *data = rest;
    Ok(*value)
}

// Unity utils/MemoryRead.cpp：2、4 字节带前缀的编码按高位优先，0xf0 后才是小端。
fn compressed(data: &mut &[u8]) -> Result<u32> {
    let [first] = take(data)?;
    Ok(match first {
        0..=0x7f => u32::from(first),
        0x80..=0xbf => u16::from_be_bytes([first & 0x3f, take::<1>(data)?[0]]) as u32,
        0xc0..=0xdf => {
            let [b, c, d] = take(data)?;
            u32::from_be_bytes([first & 0x1f, b, c, d])
        }
        0xf0 => u32::from_le_bytes(take(data)?),
        0xfe => u32::MAX - 1,
        0xff => u32::MAX,
        _ => bail!("无效压缩整数前缀 {first:#04x}"),
    })
}
