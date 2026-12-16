//! 按镜像、声明类型和成员筛选离线表。分页前只保留原始记录的引用。
use super::{contains_ignore_ascii_case, index_of, page_with_total, with_runtime};
use anyhow::{bail, ensure, Context, Result};
use il2cpp_metadata::{
    EventDef, Metadata, MethodDef, ParameterDef, PropertyDef, RuntimeView, TypeDef,
};
use serde_json::{json, Value};
use std::path::Path;

#[derive(clap::Args)]
pub struct Query {
    /// 精确匹配镜像名（含 .dll 后缀）。
    #[arg(long)]
    image: Option<String>,
    /// 声明类型全名。
    #[arg(long = "type", conflicts_with = "type_index")]
    of_type: Option<String>,
    /// types 返回的全局类型定义下标。
    #[arg(long)]
    type_index: Option<usize>,
    /// 按成员名子串匹配（忽略 ASCII 大小写）。
    #[arg(long)]
    filter: Option<String>,
    #[arg(long, default_value_t = 50)]
    pub limit: usize,
    #[arg(long, default_value_t = 0)]
    pub offset: usize,
}

#[derive(clap::Args)]
pub struct TypedQuery {
    #[command(flatten)]
    query: Query,
    /// 按解析后的数据类型名子串匹配，需要 --dll。
    #[arg(long)]
    contains: Option<String>,
}

impl Query {
    pub fn needle(&self) -> String {
        self.filter
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
    }

    pub fn types<'a>(&self, md: &'a Metadata) -> Result<&'a [TypeDef]> {
        if self.of_type.is_none() && self.type_index.is_none() {
            return image_types(md, self.image.as_deref());
        }
        select_type(
            md,
            self.image.as_deref(),
            self.of_type.as_deref(),
            self.type_index,
        )
        .map(std::slice::from_ref)
    }
}

pub fn image_types<'a>(md: &'a Metadata, image: Option<&str>) -> Result<&'a [TypeDef]> {
    let Some(name) = image else {
        return Ok(md.types());
    };
    let mut found = md
        .images()
        .iter()
        .enumerate()
        .filter(|(_, img)| md.strings().get_opt(img.name_index) == Some(name));
    let (index, _) = found.next().with_context(|| format!("找不到镜像 {name}"))?;
    ensure!(
        found.next().is_none(),
        "镜像 {name} 有多条记录，请直接用全局类型定义下标查询"
    );
    super::stats::image_types(md, index)
}

pub fn select_type<'a>(
    md: &'a Metadata,
    image: Option<&str>,
    name: Option<&str>,
    index: Option<usize>,
) -> Result<&'a TypeDef> {
    let types = image_types(md, image)?;
    let belongs = |ty: &TypeDef| types.as_ptr_range().contains(&(ty as *const _));
    if let Some(index) = index {
        let ty = md
            .types()
            .get(index)
            .with_context(|| format!("类型定义下标 {index} 越界"))?;
        ensure!(belongs(ty), "类型定义下标 {index} 不在指定镜像内");
        return Ok(ty);
    }
    let name = name.context("请指定类型全名或定义下标")?;
    let matches: Vec<_> = md
        .find_types_exact(name)
        .into_iter()
        .filter(|ty| belongs(ty))
        .collect();
    match matches.as_slice() {
        [ty] => Ok(*ty),
        [] => {
            let needle = name.to_ascii_lowercase();
            let suggestions: Vec<_> = types
                .iter()
                .map(|ty| md.type_full_name(ty))
                .filter(|full| contains_ignore_ascii_case(full, &needle))
                .take(10)
                .collect();
            if !suggestions.is_empty() {
                dtnext_log::diagnostic!("相近候选 {}", suggestions.join(", "));
            }
            bail!("找不到类型 {name}（按全名精确匹配），可用 types --filter 查询")
        }
        _ => {
            let indices: Vec<_> = matches.iter().take(10).map(|ty| index_of(md, ty)).collect();
            bail!("{name} 有 {} 个同名定义，候选下标 {indices:?}。请用 --image 缩小范围，或用 type --index / 成员命令 --type-index 选择", matches.len())
        }
    }
}

pub enum Kind<'a> {
    Properties,
    Events,
    Parameters(Option<&'a str>),
}

#[derive(Clone, Copy)]
enum Member<'a> {
    Property(&'a PropertyDef),
    Event(&'a EventDef),
    Parameter(&'a MethodDef, usize, &'a ParameterDef),
}

// v29 的访问器下标相对于声明类型的方法区间。负一表示未声明该访问器。
fn accessor<'a>(md: &'a Metadata, ty: &TypeDef, slot: i32) -> Option<&'a MethodDef> {
    md.methods_of(ty).get(usize::try_from(slot).ok()?)
}

impl Member<'_> {
    fn name<'a>(self, md: &'a Metadata) -> &'a str {
        match self {
            Self::Property(p) => md.property_name(p),
            Self::Event(e) => md.event_name(e),
            Self::Parameter(_, _, p) => md.parameter_name(p),
        }
    }

    fn type_index(self, md: &Metadata, ty: &TypeDef) -> Option<i32> {
        match self {
            Self::Property(p) => accessor(md, ty, p.get).map(|m| m.return_type).or_else(|| {
                let setter = accessor(md, ty, p.set)?;
                // 索引器的前几个参数是索引，最后一个才是属性值。
                let params = md.parameters_of(setter);
                if params.len() != usize::from(setter.parameter_count) {
                    return None;
                }
                params.last().map(|param| param.type_index)
            }),
            Self::Event(e) => Some(e.type_index),
            Self::Parameter(_, _, p) => Some(p.type_index),
        }
    }

    fn describe(self, md: &Metadata, ty: &TypeDef) -> (u32, Value, String) {
        let method = |slot| accessor(md, ty, slot).map(|m| md.method_name(m));
        match self {
            Self::Property(p) => {
                let (get, set) = (method(p.get), method(p.set));
                (
                    p.token,
                    json!({"get":get,"set":set,"attributes":p.attrs}),
                    format!("get={} set={}", get.unwrap_or("-"), set.unwrap_or("-")),
                )
            }
            Self::Event(e) => {
                let (add, remove, raise) = (method(e.add), method(e.remove), method(e.raise));
                (
                    e.token,
                    json!({"add":add,"remove":remove,"raise":raise}),
                    format!(
                        "add={} remove={} raise={}",
                        add.unwrap_or("-"),
                        remove.unwrap_or("-"),
                        raise.unwrap_or("-")
                    ),
                )
            }
            Self::Parameter(m, position, p) => {
                let name = md.method_name(m);
                (
                    p.token,
                    json!({"method":name,"methodToken":format!("{:#010x}",m.token),"position":position}),
                    format!("method={name} ({:#010x}) position={position}", m.token),
                )
            }
        }
    }
}

pub fn list(
    md: &Metadata,
    args: &TypedQuery,
    kind: Kind<'_>,
    json: bool,
    dll: Option<&Path>,
) -> Result<()> {
    let types = args.query.types(md)?;
    let show = |view: Option<&RuntimeView<'_>>| match kind {
        Kind::Properties => render(
            md,
            args,
            view,
            json,
            types.iter().flat_map(|ty| {
                md.properties_of(ty)
                    .iter()
                    .map(move |p| (ty, Member::Property(p)))
            }),
        ),
        Kind::Events => render(
            md,
            args,
            view,
            json,
            types
                .iter()
                .flat_map(|ty| md.events_of(ty).iter().map(move |e| (ty, Member::Event(e)))),
        ),
        Kind::Parameters(method) => render(
            md,
            args,
            view,
            json,
            types.iter().flat_map(|ty| {
                md.methods_of(ty)
                    .iter()
                    .filter(move |m| method.is_none_or(|n| md.method_name(m) == n))
                    .flat_map(move |m| {
                        md.parameters_of(m)
                            .iter()
                            .enumerate()
                            .map(move |(i, p)| (ty, Member::Parameter(m, i, p)))
                    })
            }),
        ),
    };
    if dll.is_some() {
        with_runtime(dll, md, |view| show(Some(view)))?;
        Ok(())
    } else {
        ensure!(
            args.contains.is_none(),
            "--contains 需要 --dll 或 IL2CPP_DLL 才能解析成员类型名"
        );
        show(None)
    }
}

fn render<'a>(
    md: &Metadata,
    args: &TypedQuery,
    view: Option<&RuntimeView<'_>>,
    json: bool,
    rows: impl Iterator<Item = (&'a TypeDef, Member<'a>)>,
) -> Result<()> {
    let needle = args.query.needle();
    let type_filter = args.contains.as_ref().map(|s| s.to_ascii_lowercase());
    let mut cache = match (view, &type_filter) {
        (Some(v), Some(_)) => vec![None; v.registration().types_count as usize],
        _ => Vec::new(),
    };
    let selected = rows.filter(|&(ty, member)| {
        if !contains_ignore_ascii_case(member.name(md), &needle) {
            return false;
        }
        let (Some(view), Some(filter)) = (view, &type_filter) else {
            return true;
        };
        let Some(index) = member.type_index(md, ty) else {
            return false;
        };
        cache.get_mut(index as usize).is_some_and(|slot| {
            *slot.get_or_insert_with(|| {
                view.resolved_name_ref(md, index)
                    .is_ok_and(|name| contains_ignore_ascii_case(name, filter))
            })
        })
    });
    let (offset, limit) = (args.query.offset, args.query.limit);
    let (page, total) = page_with_total(selected, offset, limit);
    let mut items = Vec::new();
    for (ty, member) in page {
        let owner = md.type_full_name(ty);
        let owner_index = index_of(md, ty);
        let name = member.name(md);
        let (token, mut row, details) = member.describe(md, ty);
        let index = member.type_index(md, ty);
        let resolved = view.map(|v| {
            index
                .ok_or("property_type_missing")
                .and_then(|i| v.resolved_name_ref(md, i))
        });
        if json {
            row["declaringType"] = json!(owner);
            row["declaringTypeIndex"] = json!(owner_index);
            row["name"] = json!(name);
            row["typeIndex"] = json!(index);
            row["token"] = json!(format!("{token:#010x}"));
            if let Some(result) = resolved {
                row["type"] = json!(result.ok());
                if let Err(reason) = result {
                    row["typeError"] = json!(reason);
                }
            }
            items.push(row);
        } else {
            let data_type = match resolved {
                Some(Ok(name)) => name.to_owned(),
                Some(Err(reason)) => format!("? ({reason})"),
                None => index
                    .map(|i| format!("type#{i}"))
                    .unwrap_or_else(|| "?".to_owned()),
            };
            println!(
                "[{owner_index}] {owner}::{name}  {data_type}  {details}  token={token:#010x}"
            );
        }
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"total":total,"items":items}))?
        );
    } else {
        println!("-- 共 {total} 个匹配，显示 offset={offset} limit={limit}");
    }
    Ok(())
}
