//! IL2CPP v29/31 默认值与特性声明。数据下标均相对于各自的 blob 区段。

mod attributes;
mod defaults;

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
