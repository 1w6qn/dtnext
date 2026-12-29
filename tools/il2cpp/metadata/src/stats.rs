use anyhow::{ensure, Context, Result};
use il2cpp_metadata::{Metadata, TypeDef};
use serde::Serialize;
use std::{cmp::Reverse, collections::BTreeMap};

#[derive(clap::Args)]
pub struct Args {
    /// 按镜像分组，或在各镜像内按命名空间分组。
    #[arg(long, value_enum, default_value = "image")]
    by: By,
    /// 精确匹配镜像名（含 .dll 后缀）。
    #[arg(long)]
    image: Option<String>,
    /// 精确匹配命名空间，空字符串表示全局命名空间。
    #[arg(long)]
    namespace: Option<String>,
    /// 最多显示的组数，设为 0 只看合计。
    #[arg(long, default_value_t = 50)]
    limit: usize,
    /// 跳过前 N 组。
    #[arg(long, default_value_t = 0)]
    offset: usize,
}

#[derive(Clone, Copy, PartialEq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
enum By {
    Image,
    Namespace,
}

#[derive(Default, Serialize)]
struct Counts {
    types: usize,
    fields: usize,
    methods: usize,
    parameters: usize,
    properties: usize,
    events: usize,
}

impl Counts {
    fn add_type(&mut self, md: &Metadata, ty: &TypeDef) -> Result<()> {
        let methods = md.methods_of(ty);
        ensure!(
            md.properties_of(ty).len() == usize::from(ty.property_count)
                && md.events_of(ty).len() == usize::from(ty.event_count),
            "类型 {} 的属性或事件区间越界",
            md.type_full_name(ty)
        );
        for method in methods {
            let count = usize::from(method.parameter_count);
            ensure!(
                md.parameters_of(method).len() == count,
                "方法 {}::{} 的参数区间越界",
                md.type_full_name(ty),
                md.method_name(method)
            );
            self.parameters += count;
        }
        self.types += 1;
        self.fields += usize::from(ty.field_count);
        self.methods += methods.len();
        self.properties += usize::from(ty.property_count);
        self.events += usize::from(ty.event_count);
        Ok(())
    }

    fn add_group(&mut self, group: &Self) {
        self.types += group.types;
        self.fields += group.fields;
        self.methods += group.methods;
        self.parameters += group.parameters;
        self.properties += group.properties;
        self.events += group.events;
    }

    fn print(&self, label: &str) {
        println!(
            "{:>8} {:>9} {:>9} {:>10} {:>10} {:>8}  {}",
            self.types,
            self.fields,
            self.methods,
            self.parameters,
            self.properties,
            self.events,
            label
        );
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Group<'a> {
    image_index: usize,
    image: &'a str,
    namespace: Option<&'a str>,
    #[serde(flatten)]
    counts: Counts,
}

pub(crate) fn image_types(md: &Metadata, image_index: usize) -> Result<&[TypeDef]> {
    let img = md
        .images()
        .get(image_index)
        .with_context(|| format!("镜像下标 {image_index} 越界"))?;
    if img.type_count == 0 {
        return Ok(&[]);
    }
    usize::try_from(img.type_start)
        .ok()
        .and_then(|start| md.types().get(start..))
        .and_then(|tail| tail.get(..img.type_count as usize))
        .with_context(|| {
            format!(
                "镜像 [{image_index}] {} 的类型区间越界",
                md.strings().get_lossy(img.name_index)
            )
        })
}

pub fn report(md: &Metadata, args: &Args, json: bool) -> Result<()> {
    let mut groups = Vec::new();
    let mut totals = Counts::default();
    let mut matched_image = false;
    for (image_index, img) in md.images().iter().enumerate() {
        let image = md.string(img.name_index)?;
        if args.image.as_deref().is_some_and(|name| image != name) {
            continue;
        }
        matched_image = true;
        let types = image_types(md, image_index)?;
        let mut buckets = BTreeMap::<Option<&str>, Counts>::new();
        if args.by == By::Image && args.namespace.is_none() {
            buckets.insert(None, Counts::default());
        }
        for ty in types {
            let ns = md.string(ty.namespace_index)?;
            if args.namespace.as_deref().is_some_and(|name| ns != name) {
                continue;
            }
            let key = (args.by == By::Namespace).then_some(ns);
            buckets.entry(key).or_default().add_type(md, ty)?;
        }
        for (namespace, counts) in buckets {
            totals.add_group(&counts);
            groups.push(Group {
                image_index,
                image,
                namespace,
                counts,
            });
        }
    }
    if let Some(name) = &args.image {
        ensure!(matched_image, "找不到镜像 {name}");
    }
    groups.sort_by_key(|g| (Reverse(g.counts.types), g.image, g.namespace, g.image_index));
    let total = groups.len();
    let items =
        &groups[args.offset.min(total)..args.offset.saturating_add(args.limit).min(total)];
    if json {
        let result = serde_json::json!({
            "by": args.by, "total": total, "totals": totals, "items": items,
        });
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    println!(
        "{:>8} {:>9} {:>9} {:>10} {:>10} {:>8}  [#] image{}",
        "types",
        "fields",
        "methods",
        "parameters",
        "properties",
        "events",
        if args.by == By::Namespace {
            "  namespace"
        } else {
            ""
        }
    );
    for group in items {
        let mut label = format!("[{}] {}", group.image_index, group.image);
        if let Some(ns) = group.namespace {
            label.push_str("  ");
            label.push_str(if ns.is_empty() { "<global>" } else { ns });
        }
        group.counts.print(&label);
    }
    totals.print("合计");
    println!(
        "-- 共 {total} 组，显示 offset={} limit={}",
        args.offset, args.limit
    );
    Ok(())
}
