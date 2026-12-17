//! v29 声明关系。类型定义下标与 Il2CppType 下标属于不同的表。
use crate::{contains_ignore_ascii_case, index_of, members, page_with_total};
use anyhow::{ensure, Context, Result};
use il2cpp_metadata::{registry::type_kind, Metadata, RuntimeView, TypeDef};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet, VecDeque},
};

#[derive(clap::Args)]
pub struct Args {
    /// 类型全名。generics 和 dependencies 可省略。
    #[arg(long = "type", conflicts_with = "type_index")]
    type_name: Option<String>,
    /// 全局类型定义下标，可区分同名类型。
    #[arg(long)]
    type_index: Option<usize>,
    /// 精确限定查询起点所在镜像（含 .dll 后缀）。
    #[arg(long)]
    image: Option<String>,
    /// 按关系文本子串匹配，忽略 ASCII 大小写。
    #[arg(long)]
    filter: Option<String>,
    #[arg(long, default_value_t = 50)]
    limit: usize,
    #[arg(long, default_value_t = 0)]
    offset: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Generics,
    Inheritance,
    Interfaces,
    Nested,
    References,
    Dependencies,
}

struct Output<'a> {
    args: &'a Args,
    json: bool,
    resolution: &'static str,
}

impl Output<'_> {
    fn print<T>(
        &self,
        rows: impl Iterator<Item = T>,
        render: impl Fn(T) -> (String, Value),
    ) -> Result<()> {
        let (offset, limit) = (self.args.offset, self.args.limit);
        let filter = self
            .args
            .filter
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        // 热门类型可有大量引用，无过滤时只展开当前页的名字。
        let (page, total) = if filter.is_empty() {
            let (page, total) = page_with_total(rows, offset, limit);
            (page.into_iter().map(render).collect::<Vec<_>>(), total)
        } else {
            page_with_total(
                rows.map(render)
                    .filter(|(line, _)| contains_ignore_ascii_case(line, &filter)),
                offset,
                limit,
            )
        };
        if self.json {
            let items: Vec<_> = page.into_iter().map(|(_, item)| item).collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "resolution": self.resolution, "total":total, "items":items
                }))?
            );
        } else {
            for (line, _) in page {
                println!("{line}");
            }
            println!(
                "-- 共 {total} 个匹配，显示 offset={offset} limit={limit}，解析方式 {}",
                self.resolution
            );
        }
        Ok(())
    }
}

fn indices(md: &Metadata, section: &str) -> Result<Vec<i32>> {
    let bytes = md
        .section_bytes(section)
        .with_context(|| format!("缺少 {section} 区段"))?;
    ensure!(bytes.len() % 4 == 0, "{section} 区段长度不是 4 的倍数");
    Ok(bytes
        .chunks_exact(4)
        .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
        .collect())
}

fn range<'a, T>(table: &'a [T], start: i32, count: i32, name: &str) -> Result<&'a [T]> {
    if count == 0 {
        return Ok(&[]);
    }
    ensure!(
        start >= 0 && count >= 0,
        "{name} 区间非法，start={start} count={count}"
    );
    table
        .get(start as usize..start as usize + count as usize)
        .with_context(|| {
            format!(
                "{name} 区间越界，start={start} count={count} len={}",
                table.len()
            )
        })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TypeRef {
    type_index: i32,
    definition_index: Option<usize>,
    name: Option<String>,
}

impl std::fmt::Display for TypeRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(i) = self.definition_index {
            write!(f, "[{i}] ")?;
        }
        write!(
            f,
            "{} (type#{})",
            self.name.as_deref().unwrap_or("?"),
            self.type_index
        )
    }
}

struct Types<'a> {
    md: &'a Metadata,
    view: Option<&'a RuntimeView<'a>>,
    byval: HashMap<i32, Option<usize>>,
    primitives: OnceCell<HashMap<u8, Option<usize>>>,
}

impl<'a> Types<'a> {
    fn new(md: &'a Metadata, view: Option<&'a RuntimeView<'a>>) -> Self {
        let mut byval = HashMap::with_capacity(md.types().len());
        for (i, ty) in md.types().iter().enumerate() {
            if ty.byval_type_index >= 0 {
                byval
                    .entry(ty.byval_type_index)
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(i));
            }
        }
        Self {
            md,
            view,
            byval,
            primitives: OnceCell::new(),
        }
    }

    fn definition(&self, index: i32) -> Option<usize> {
        if let Some(&Some(i)) = self.byval.get(&index) {
            return Some(i);
        }
        let view = self.view?;
        let mut ty = view.read_type(index.try_into().ok()?).ok()?;
        // 泛型实例按开放类型定义归组，展示时仍保留完整实参和原始下标。
        if ty.kind == type_kind::GENERICINST {
            let rva = view.pe().pointer_to_rva(ty.data)?;
            let base = view.type_index_from_pointer(view.pe().read_pointer_at_rva(rva).ok()?)?;
            ty = view.read_type(base.try_into().ok()?).ok()?;
        }
        match ty.kind {
            type_kind::CLASS | type_kind::VALUETYPE => ty
                .type_definition_index()
                .filter(|&i| i < self.md.types().len()),
            // 字段属性会产生不同的 Il2CppType 记录。基础类型的 union 不含定义下标，
            // 仅当此 kind 在 byval 表中唯一时才能反查。
            type_kind::VOID..=type_kind::STRING
            | type_kind::TYPEDBYREF
            | type_kind::I
            | type_kind::U
            | type_kind::OBJECT => self
                .primitives
                .get_or_init(|| {
                    let mut map = HashMap::new();
                    for (i, def) in self.md.types().iter().enumerate() {
                        if let Ok(t) = view.read_type(def.byval_type_index as u32) {
                            map.entry(t.kind)
                                .and_modify(|slot| *slot = None)
                                .or_insert(Some(i));
                        }
                    }
                    map
                })
                .get(&ty.kind)
                .copied()
                .flatten(),
            _ => None,
        }
    }

    fn describe(&self, index: i32, definition: Option<usize>) -> TypeRef {
        let name = self
            .view
            .and_then(|v| v.resolved_name(self.md, index).ok())
            .or_else(|| definition.map(|i| self.md.type_full_name(&self.md.types()[i])));
        TypeRef {
            type_index: index,
            definition_index: definition,
            name,
        }
    }

    fn owner(&self, i: usize) -> TypeRef {
        let ty = &self.md.types()[i];
        TypeRef {
            type_index: ty.byval_type_index,
            definition_index: Some(i),
            name: Some(self.md.type_full_name(ty)),
        }
    }
}

pub fn report(
    md: &Metadata,
    view: Option<&RuntimeView<'_>>,
    args: &Args,
    kind: Kind,
    json: bool,
) -> Result<()> {
    let image = args.image.as_deref();
    let root = if args.type_name.is_some()
        || args.type_index.is_some()
        || !matches!(kind, Kind::Generics | Kind::Dependencies)
    {
        Some(index_of(
            md,
            members::select_type(md, image, args.type_name.as_deref(), args.type_index)?,
        ))
    } else {
        None
    };
    let out = Output {
        args,
        json,
        resolution: match kind {
            Kind::Dependencies | Kind::Nested => "metadata",
            _ if view.is_some() => "metadata+dll",
            _ => "byval",
        },
    };
    if kind == Kind::Dependencies {
        return dependencies(md, root, &out);
    }
    let types = Types::new(md, view);
    if kind == Kind::Generics {
        let selected = match root {
            Some(i) => std::slice::from_ref(&md.types()[i]),
            None => members::image_types(md, image)?,
        };
        return generics(&types, selected, &out);
    }
    let root = root.context("请提供 --type 或 --type-index")?;
    match kind {
        Kind::References => references(&types, root, &out),
        Kind::Interfaces => interfaces(&types, root, &out),
        _ => hierarchy(&types, root, kind == Kind::Nested, &out),
    }
}

fn generics(types: &Types<'_>, selected: &[TypeDef], out: &Output<'_>) -> Result<()> {
    let md = types.md;
    let constraints = indices(md, "genericParameterConstraints")?;
    let mut rows = Vec::new();
    for (ci, c) in md.generic_containers().iter().enumerate() {
        let (owner, method) = match c.is_method {
            0 => (c.owner_index, None),
            1 => {
                let m = md
                    .methods()
                    .get(c.owner_index as usize)
                    .context("泛型方法下标越界")?;
                ensure!(
                    m.generic_container == ci as i32,
                    "泛型方法的容器下标不一致 #{ci}"
                );
                (m.declaring_type, Some(c.owner_index))
            }
            _ => anyhow::bail!("泛型容器 #{ci} 的 is_method 非法"),
        };
        let ty = md
            .types()
            .get(owner as usize)
            .context("泛型所属类型下标越界")?;
        if !selected.as_ptr_range().contains(&(ty as *const _)) {
            continue;
        }
        ensure!(
            method.is_some() || ty.generic_container_index == ci as i32,
            "泛型类型的容器下标不一致 #{ci}"
        );
        for (slot, p) in range(
            md.generic_parameters(),
            c.generic_parameter_start,
            c.type_argc,
            "genericParameters",
        )?
        .iter()
        .enumerate()
        {
            ensure!(p.owner_index == ci as i32, "泛型参数与容器 #{ci} 不一致");
            let bounds = range(
                &constraints,
                p.constraints_start.into(),
                p.constraints_count.into(),
                "genericParameterConstraints",
            )?;
            rows.push((
                owner as usize,
                method,
                ci,
                c.generic_parameter_start as usize + slot,
                p,
                bounds,
            ));
        }
    }
    out.print(rows.into_iter(), |(i,method,ci,pi,p,bounds)| {
        let owner = types.owner(i);
        let name = md.strings().get_lossy(p.name_index);
        let method_name = method.map(|j|md.method_name(&md.methods()[j as usize]));
        let suffix = method_name.map(|s|format!("::{s}")).unwrap_or_default();
        let constraints: Vec<_> = bounds.iter().map(|&idx| types.describe(idx,types.definition(idx))).collect();
        let flags: Vec<_> = [(1,"out"),(2,"in"),(4,"class"),(8,"struct"),(16,"new()")]
            .into_iter().filter_map(|(mask,label)| (p.flags & mask != 0).then_some(label)).collect();
        let details = flags.iter().map(|s|s.to_string()).chain(constraints.iter().map(ToString::to_string)).collect::<Vec<_>>().join(", ");
        let line = format!("{owner}{suffix} <{}:{name}> flags={:#x} {details}",p.num,p.flags);
        let item = json!({
            "owner":owner,"methodIndex":method,"method":method_name,"containerIndex":ci,"parameterIndex":pi,
            "name":name,"position":p.num,"flags":p.flags,"attributes":flags,"constraints":constraints
        });
        (line, item)
    })
}

#[derive(Clone, Copy)]
struct Edge {
    owner: usize,
    raw: i32,
    target: Option<usize>,
}

impl Edge {
    fn render(self, types: &Types<'_>, kind: &str, depth: usize, cycle: bool) -> (String, Value) {
        let owner = types.owner(self.owner);
        let target = types.describe(self.raw, self.target);
        let warning = if cycle { " [cycle]" } else { "" };
        (
            format!("{kind} depth={depth} {owner} -> {target}{warning}"),
            json!({
                "kind":kind,"depth":depth,"owner":owner,"target":target,"cycle":cycle
            }),
        )
    }
}

fn interfaces(types: &Types<'_>, root: usize, out: &Output<'_>) -> Result<()> {
    let table = indices(types.md, "interfaces")?;
    let mut rows = Vec::new();
    for (owner, ty) in types.md.types().iter().enumerate() {
        for &raw in range(
            &table,
            ty.interfaces_start,
            ty.interfaces_count.into(),
            "interfaces",
        )? {
            let target = types.definition(raw);
            if owner == root || target == Some(root) {
                rows.push(Edge { owner, raw, target });
            }
        }
    }
    out.print(rows.into_iter(), |edge| {
        let kind = if edge.owner == root {
            "interface"
        } else {
            "implementor"
        };
        edge.render(types, kind, 1, edge.target == Some(edge.owner))
    })
}

fn hierarchy(types: &Types<'_>, root: usize, nested: bool, out: &Output<'_>) -> Result<()> {
    let md = types.md;
    let mut parents = vec![None; md.types().len()];
    let mut children = vec![Vec::new(); md.types().len()];
    let (up, down) = if nested {
        // nestedTypes 存定义下标，declaring_type_index 则是外层类型的 Il2CppType 下标。
        let table = indices(md, "nestedTypes")?;
        for (outer, ty) in md.types().iter().enumerate() {
            for &i in range(
                &table,
                ty.nested_types_start,
                ty.nested_type_count.into(),
                "nestedTypes",
            )? {
                let owner = i as usize;
                let child = md
                    .types()
                    .get(owner)
                    .context("nestedTypes 中的定义下标越界")?;
                ensure!(parents[owner].is_none(), "嵌套类型 #{i} 重复声明");
                ensure!(
                    child.declaring_type_index == ty.byval_type_index,
                    "嵌套类型 #{i} 的外层声明不一致"
                );
                let edge = Edge {
                    owner,
                    raw: child.declaring_type_index,
                    target: Some(outer),
                };
                parents[owner] = Some(edge);
                children[outer].push(edge);
            }
        }
        ("outer", "nested")
    } else {
        for (owner, ty) in md.types().iter().enumerate() {
            let raw = ty.parent_type_index;
            if raw == -1 {
                continue;
            }
            let edge = Edge {
                owner,
                raw,
                target: types.definition(raw),
            };
            parents[owner] = Some(edge);
            if let Some(i) = edge.target {
                children[i].push(edge);
            }
        }
        ("parent", "descendant")
    };
    let mut rows = Vec::new();
    let mut seen = HashSet::from([root]);
    let mut current = root;
    while let Some(edge) = parents[current] {
        let cycle = edge.target.is_some_and(|i| seen.contains(&i));
        rows.push((edge, up, seen.len(), cycle));
        let Some(next) = edge.target.filter(|_| !cycle) else {
            break;
        };
        seen.insert(next);
        current = next;
    }
    let mut queue = VecDeque::from([(root, 0)]);
    seen.clear();
    seen.insert(root);
    while let Some((i, depth)) = queue.pop_front() {
        for &edge in &children[i] {
            if seen.insert(edge.owner) {
                rows.push((edge, down, depth + 1, false));
                queue.push_back((edge.owner, depth + 1));
            }
        }
    }
    out.print(rows.into_iter(), |(edge, kind, depth, cycle)| {
        edge.render(types, kind, depth, cycle)
    })
}

fn dependencies(md: &Metadata, root: Option<usize>, out: &Output<'_>) -> Result<()> {
    let image = if let Some(i) = root {
        Some(md.image_of_type_index(i).context("所选类型没有所属镜像")?)
    } else if let Some(name) = out.args.image.as_deref() {
        let mut images = md
            .images()
            .iter()
            .filter(|img| md.strings().get_opt(img.name_index) == Some(name));
        let img = images
            .next()
            .with_context(|| format!("找不到镜像 {name}"))?;
        ensure!(
            images.next().is_none(),
            "镜像名 {name} 不唯一，请使用 --type-index"
        );
        Some(img)
    } else {
        None
    };
    let selected = image.map(|img| img.assembly_index as usize);
    if let Some(i) = selected {
        ensure!(i < md.assemblies().len(), "所选镜像的程序集下标越界");
    }
    let table = indices(md, "referencedAssemblies")?;
    let mut rows = Vec::new();
    for (i, asm) in md.assemblies().iter().enumerate() {
        for &target in range(
            &table,
            asm.referenced_assembly_start,
            asm.referenced_assembly_count,
            "referencedAssemblies",
        )? {
            if selected.is_none_or(|s| s == i || s == target as usize) {
                rows.push((i, target));
            }
        }
    }
    out.print(rows.into_iter(), |(i,j)| {
        let kind = if selected == Some(j as usize) && selected != Some(i) { "dependent" } else { "dependency" };
        let owner = md.assembly_name(&md.assemblies()[i]);
        let target = md.assemblies().get(j as usize).map(|a|md.assembly_name(a));
        let line = format!("{kind} [{i}] {owner} -> [{j}] {}",target.as_deref().unwrap_or("?"));
        let item = json!({
            "kind":kind,"assemblyIndex":i,"assembly":owner,"targetAssemblyIndex":j,"targetAssembly":target
        });
        (line, item)
    })
}

fn references(types: &Types<'_>, root: usize, out: &Output<'_>) -> Result<()> {
    let md = types.md;
    let mut cache = HashMap::new();
    let rows = md.types().iter().enumerate().flat_map(|(i, ty)| {
        let mut matches = Vec::new();
        let mut check = |raw: i32, kind: &'static str, token: u32, name, parameter| {
            if *cache
                .entry(raw)
                .or_insert_with(|| types.definition(raw) == Some(root))
            {
                matches.push((i, raw, kind, token, name, parameter));
            }
        };
        for f in md.fields_of(ty) {
            check(f.type_index, "field", f.token, md.field_name(f), None);
        }
        for p in md.properties_of(ty) {
            if let Some(raw) = members::Member::Property(p).type_index(md, ty) {
                check(raw, "property", p.token, md.property_name(p), None);
            }
        }
        for e in md.events_of(ty) {
            check(e.type_index, "event", e.token, md.event_name(e), None);
        }
        for m in md.methods_of(ty) {
            check(m.return_type, "return", m.token, md.method_name(m), None);
            for (pos, p) in md.parameters_of(m).iter().enumerate() {
                check(
                    p.type_index,
                    "parameter",
                    m.token,
                    md.method_name(m),
                    Some((pos, md.parameter_name(p), p.token)),
                );
            }
        }
        matches
    });
    out.print(rows, |(i,raw,kind,token,name,parameter)| {
        let owner = types.owner(i);
        let target = types.describe(raw,Some(root));
        let suffix = parameter.map(|(pos,p,_)|format!("({pos}:{p})")).unwrap_or_default();
        let token = format!("{token:#010x}");
        let line = format!("{kind} {owner}::{name}{suffix} {token} -> {target}");
        let item = json!({
            "kind":kind,"owner":owner,"name":name,"token":token,"target":target,
            "parameter":parameter.map(|(pos,p,t)|json!({"position":pos,"name":p,"token":format!("{t:#010x}")}))
        });
        (line, item)
    })
}
