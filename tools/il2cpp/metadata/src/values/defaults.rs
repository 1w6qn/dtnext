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
