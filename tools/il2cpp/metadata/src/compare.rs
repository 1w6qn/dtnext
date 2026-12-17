//! 按声明比较两份离线元数据。下标只用于解析各自文件内的引用。
use crate::{index_of, members, page_with_total, session::Session, stats};
use anyhow::{ensure, Context, Result};
use il2cpp_metadata::{Metadata, MethodDef, RuntimeView, TypeDef};
use serde::Serialize;
use serde_json::json;
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

#[derive(clap::Args)]
pub struct Args {
    /// 旧版 global-metadata.dat。
    #[arg(long)]
    baseline: PathBuf,
    /// 与旧版元数据配套的 DLL。两侧均绑定 DLL 后才比较成员数据类型。
    #[arg(long)]
    baseline_dll: Option<PathBuf>,
    /// 精确匹配镜像名（含 .dll 后缀）。
    #[arg(long)]
    image: Option<String>,
    /// 精确匹配声明类型全名，嵌套类型用 Outer+Inner。
    #[arg(long = "type")]
    of_type: Option<String>,
    #[arg(long, default_value_t = 50)]
    limit: usize,
    #[arg(long, default_value_t = 0)]
    offset: usize,
}

#[derive(clap::Args)]
pub struct SignatureArgs {
    /// 精确匹配镜像名（含 .dll 后缀）。
    #[arg(long)]
    image: Option<String>,
    /// 声明类型全名。
    #[arg(
        long = "type",
        required_unless_present = "type_index",
        conflicts_with = "type_index"
    )]
    of_type: Option<String>,
    /// types 返回的全局类型定义下标。
    #[arg(long)]
    type_index: Option<usize>,
    /// 精确匹配方法名。
    #[arg(long)]
    method: String,
    /// 按顺序重复指定参数类型，精确匹配完整参数列表。
    #[arg(long)]
    param: Vec<String>,
    /// 逗号分隔的完整参数类型列表，空字符串表示零参。
    #[arg(long, conflicts_with = "param")]
    params: Option<String>,
    /// 精确匹配返回类型。
    #[arg(long)]
    returns: Option<String>,
    /// 方法泛型参数个数。
    #[arg(long)]
    arity: Option<u32>,
    #[arg(long, default_value_t = 50)]
    limit: usize,
    #[arg(long, default_value_t = 0)]
    offset: usize,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
struct Method<'a> {
    generic_arity: u32,
    parameters: Vec<Cow<'a, str>>,
    return_type: Cow<'a, str>,
    flags: u16,
}

struct Source<'a> {
    md: &'a Metadata,
    view: Option<&'a RuntimeView<'a>>,
}

impl<'a> Source<'a> {
    fn name(&self, index: i32) -> Result<Cow<'a, str>> {
        let Some(view) = self.view else {
            return Ok(Cow::Borrowed("?"));
        };
        let name = view
            .resolved_name_ref(self.md, index)
            .map_err(|why| anyhow::anyhow!("无法解析数据类型 {index}（{why}）"))?;
        // v29 类型记录最后一个字节的低 5 位是修饰符数量，bit 5 标记按引用传递。
        if view.read_type(index as u32)?.num_mods & 0x20 != 0 && !name.ends_with('&') {
            return Ok(Cow::Owned(format!("{name}&")));
        }
        Ok(Cow::Borrowed(name))
    }

    fn arity(&self, container: i32) -> Result<u32> {
        if container == -1 {
            return Ok(0);
        }
        self.md
            .generic_containers()
            .get(container as usize)
            .and_then(|c| c.type_argc.try_into().ok())
            .with_context(|| format!("泛型容器 {container} 无效"))
    }

    fn method(&self, m: &MethodDef) -> Result<Method<'a>> {
        let params = self.md.parameters_of(m);
        ensure!(
            params.len() == usize::from(m.parameter_count),
            "方法 {} 的参数区间越界",
            self.md.method_name(m)
        );
        Ok(Method {
            generic_arity: self.arity(m.generic_container)?,
            parameters: params
                .iter()
                .map(|p| self.name(p.type_index))
                .collect::<Result<_>>()?,
            return_type: self.name(m.return_type)?,
            flags: m.flags,
        })
    }
}

pub fn signature(
    md: &Metadata,
    view: Option<&RuntimeView<'_>>,
    args: &SignatureArgs,
    json: bool,
) -> Result<()> {
    ensure!(
        view.is_some(),
        "signature 需要 --dll 或 IL2CPP_DLL 解析参数与返回类型"
    );
    let source = Source { md, view };
    let ty = members::select_type(
        md,
        args.image.as_deref(),
        args.of_type.as_deref(),
        args.type_index,
    )?;
    let index = index_of(md, ty);
    let image = md.string(
        md.image_of_type_index(index)
            .context("类型没有所属镜像")?
            .name_index,
    )?;
    let owner = md.type_full_name(ty);
    let mut matches = Vec::new();
    // 比较规范化后的整串，不在泛型实参或多维数组内部拆分。
    let normalize = |s: &str| s.split(',').map(str::trim).collect::<Vec<_>>().join(",");
    let params = args.params.as_deref().map(normalize);
    for m in md
        .methods_of(ty)
        .iter()
        .filter(|m| md.method_name(m) == args.method)
    {
        let sig = source.method(m)?;
        if args.arity.is_some_and(|n| n != sig.generic_arity)
            || args
                .returns
                .as_deref()
                .is_some_and(|r| r != sig.return_type)
            || (!args.param.is_empty() && sig.parameters != args.param)
            || params
                .as_ref()
                .is_some_and(|p| *p != normalize(&sig.parameters.join(",")))
        {
            continue;
        }
        matches.push((m, sig));
    }
    let (page, total) = page_with_total(matches.into_iter(), args.offset, args.limit);
    let mut items = Vec::new();
    for (m, sig) in page {
        let generic = if sig.generic_arity == 0 {
            String::new()
        } else {
            format!("``{}", sig.generic_arity)
        };
        let text = format!(
            "{} {owner}::{}{generic}({})",
            sig.return_type,
            args.method,
            sig.parameters.join(", ")
        );
        let token = format!("{:#010x}", m.token);
        if json {
            let mut row = serde_json::to_value(sig)?;
            row["image"] = json!(image);
            row["type"] = json!(owner);
            row["typeIndex"] = json!(index);
            row["method"] = json!(args.method);
            row["token"] = json!(token);
            row["signature"] = json!(text);
            items.push(row);
        } else {
            println!("{image} {token} {text}");
        }
    }
    if json {
        println!(
            "{}",
            json!({"total": total,"offset": args.offset,"limit":args.limit,"items":items})
        );
    } else {
        println!("共 {total} 个匹配方法");
    }
    Ok(())
}

type Types<'a> = BTreeMap<(&'a str, String), [Option<&'a TypeDef>; 2]>;

fn collect_types<'a>(
    md: &'a Metadata,
    args: &Args,
    side: usize,
    types: &mut Types<'a>,
) -> Result<()> {
    // 仅 namespace.name 会把不同外层类的同名嵌套类型放进同一组。
    let mut byval = HashMap::new();
    for ty in md.types() {
        ensure!(
            byval.insert(ty.byval_type_index, ty).is_none(),
            "重复的 byval 下标 {}",
            ty.byval_type_index
        );
    }
    for (i, img) in md.images().iter().enumerate() {
        let image = md.string(img.name_index)?;
        if args.image.as_deref().is_some_and(|s| s != image) {
            continue;
        }
        for ty in stats::image_types(md, i)? {
            let mut outer = ty;
            let mut nested = Vec::new();
            while outer.declaring_type_index != -1 {
                ensure!(
                    nested.len() < 128,
                    "类型 {} 的声明链过深或有环",
                    md.type_name(ty)
                );
                nested.push(md.string(outer.name_index)?);
                outer = byval
                    .get(&outer.declaring_type_index)
                    .context("嵌套类型缺少外层声明")?;
            }
            let mut name = md.type_full_name(outer);
            for part in nested.into_iter().rev() {
                name.push('+');
                name.push_str(part);
            }
            if args.of_type.as_deref().is_some_and(|s| s != name) {
                continue;
            }
            let slots = types.entry((image, name)).or_default();
            ensure!(
                slots[side].replace(ty).is_none(),
                "镜像 {image} 内类型 {} 重名，无法确定版本对应关系",
                md.type_full_name(ty)
            );
        }
    }
    Ok(())
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum Shape<'a> {
    Type {
        category: &'static str,
        flags: u32,
        generic_arity: u32,
        parent: Option<Cow<'a, str>>,
    },
    Field {
        field_type: Cow<'a, str>,
        flags: Option<u16>,
    },
    Property {
        get: Option<Method<'a>>,
        set: Option<Method<'a>>,
        flags: u32,
    },
    Method(Method<'a>),
    Event {
        event_type: Cow<'a, str>,
        add: bool,
        remove: bool,
        raise: bool,
    },
}

type Declarations<'a> = BTreeMap<(&'static str, &'a str), [Vec<Shape<'a>>; 2]>;

impl<'a> Source<'a> {
    fn collect(
        &self,
        ty: &TypeDef,
        schema: bool,
        side: usize,
        out: &mut Declarations<'a>,
    ) -> Result<()> {
        let mut add = |kind, name, shape| out.entry((kind, name)).or_default()[side].push(shape);
        let category = if ty.is_enum() {
            "enum"
        } else if ty.is_interface() {
            "interface"
        } else if ty.is_value_type() {
            "struct"
        } else {
            "class"
        };
        add(
            "type",
            "",
            Shape::Type {
                category,
                flags: ty.flags,
                generic_arity: self.arity(ty.generic_container_index)?,
                parent: (ty.parent_type_index != -1)
                    .then(|| self.name(ty.parent_type_index))
                    .transpose()?,
            },
        );
        for f in self.md.fields_of(ty) {
            let flags = self
                .view
                .map(|v| v.read_type(f.type_index as u32).map(|t| t.attrs))
                .transpose()?;
            add(
                "field",
                self.md.string(f.name_index)?,
                Shape::Field {
                    field_type: self.name(f.type_index)?,
                    flags,
                },
            );
        }
        let methods = self.md.methods_of(ty);
        let accessor = |slot: i32| -> Result<Option<Method<'a>>> {
            if slot == -1 {
                return Ok(None);
            }
            let method = methods.get(slot as usize).context("属性访问器下标越界")?;
            self.method(method).map(Some)
        };
        let properties = self.md.properties_of(ty);
        ensure!(
            properties.len() == usize::from(ty.property_count),
            "属性区间越界"
        );
        for p in properties {
            add(
                "property",
                self.md.string(p.name_index)?,
                Shape::Property {
                    get: accessor(p.get)?,
                    set: accessor(p.set)?,
                    flags: p.attrs,
                },
            );
        }
        if !schema {
            for m in methods {
                add(
                    "method",
                    self.md.string(m.name_index)?,
                    Shape::Method(self.method(m)?),
                );
            }
            let events = self.md.events_of(ty);
            ensure!(events.len() == usize::from(ty.event_count), "事件区间越界");
            for e in events {
                add(
                    "event",
                    self.md.string(e.name_index)?,
                    Shape::Event {
                        event_type: self.name(e.type_index)?,
                        add: e.add >= 0,
                        remove: e.remove >= 0,
                        raise: e.raise >= 0,
                    },
                );
            }
        }
        Ok(())
    }
}

// 同名重载按签名多重集相消。没有足够信息把旧重载一一配对到新重载。
fn differences<T: Ord>([mut before, mut after]: [Vec<T>; 2]) -> (Vec<T>, Vec<T>) {
    before.sort_unstable();
    after.sort_unstable();
    let mut left = before.into_iter().peekable();
    let mut right = after.into_iter().peekable();
    let (mut old, mut new) = (Vec::new(), Vec::new());
    while let (Some(a), Some(b)) = (left.peek(), right.peek()) {
        match a.cmp(b) {
            std::cmp::Ordering::Less => old.extend(left.next()),
            std::cmp::Ordering::Greater => new.extend(right.next()),
            std::cmp::Ordering::Equal => {
                left.next();
                right.next();
            }
        }
    }
    old.extend(left);
    new.extend(right);
    (old, new)
}

pub fn report(
    md: &Metadata,
    view: Option<&RuntimeView<'_>>,
    args: &Args,
    schema: bool,
    json: bool,
) -> Result<()> {
    let baseline = Metadata::open(&args.baseline)
        .with_context(|| format!("读取基线 {}", args.baseline.display()))?;
    let mut types = Types::new();
    collect_types(&baseline, args, 0, &mut types)?;
    collect_types(md, args, 1, &mut types)?;
    ensure!(
        !types.is_empty() || (args.of_type.is_none() && args.image.is_none()),
        "两侧均未找到匹配的镜像或类型"
    );
    let pe = std::cell::OnceCell::new();
    let baseline_session = Session::new(&baseline, args.baseline_dll.as_deref(), &pe);
    let old_view = baseline_session.view()?;
    // 仅一侧有 DLL 时两侧一同降级，避免把解析能力的差异算成声明变化。
    let typed = old_view.is_some() && view.is_some();
    let sources = [
        Source {
            md: &baseline,
            view: old_view.filter(|_| typed),
        },
        Source {
            md,
            view: view.filter(|_| typed),
        },
    ];
    let mut counts = BTreeMap::from([("added", 0usize), ("removed", 0), ("changed", 0)]);
    let mut total = 0;
    let mut items = Vec::new();
    for ((image, owner), pair) in &types {
        let mut declarations = Declarations::new();
        for (i, ty) in pair.iter().enumerate() {
            if let Some(ty) = ty {
                sources[i]
                    .collect(ty, schema, i, &mut declarations)
                    .with_context(|| format!("解析 {image} {owner}"))?;
            }
        }
        for ((kind, name), shapes) in declarations {
            if shapes[0] == shapes[1] {
                continue;
            }
            let (before, after) = differences(shapes);
            let change = match (before.is_empty(), after.is_empty()) {
                (true, true) => continue,
                (true, false) => "added",
                (false, true) => "removed",
                (false, false) => "changed",
            };
            *counts.entry(change).or_default() += 1;
            if total >= args.offset && items.len() < args.limit {
                let mut row = json!({"image":image,"type":owner,"kind":kind,"name":name,
                        "change":change,"before":before,"after":after});
                if schema {
                    row["compatibility"] = json!(if before.is_empty() {
                        "additive"
                    } else {
                        "potentiallyBreaking"
                    });
                }
                items.push(row);
            }
            total += 1;
        }
    }
    let warning = (!typed).then_some("缺少 --dll 或 --baseline-dll，? 表示未知类型。无法比较具体数据类型、字段标志及仅参数类型不同的重载。");
    if json {
        println!(
            "{}",
            json!({"schema":schema,"typed":typed,"warning":warning,"total":total,"counts":counts,
                "offset":args.offset,"limit":args.limit,"items":items})
        );
    } else {
        if let Some(warning) = warning {
            println!("{warning}");
        }
        println!(
            "共 {total} 组变化，新增 {}，移除 {}，变更 {}",
            counts["added"], counts["removed"], counts["changed"]
        );
        for row in items {
            let value = |key: &str| row[key].as_str().unwrap_or_default();
            println!(
                "{} {} {} {} {} {} {} -> {}",
                value("image"),
                value("type"),
                value("kind"),
                value("name"),
                value("change"),
                value("compatibility"),
                row["before"],
                row["after"]
            );
        }
    }
    Ok(())
}
