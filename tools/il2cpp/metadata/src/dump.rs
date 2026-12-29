use super::types::format_full_name;
use super::*;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DumpField<'a> {
    name: &'a str,
    token: u32,
    type_index: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    binding: Option<FieldBinding<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FieldBinding<'a> {
    #[serde(flatten)]
    pub(super) name: ResolvedName<'a>,
    pub(super) offset: Option<i32>,
    pub(super) layout: il2cpp_metadata::layout::FieldLayout,
}

impl<'a> FieldBinding<'a> {
    pub(super) fn resolve(
        view: &'a RuntimeView<'_>,
        md: &Metadata,
        owner: &TypeDef,
        sizes: Option<il2cpp_metadata::TypeDefinitionSizes>,
        field: &il2cpp_metadata::FieldDef,
        index: usize,
        ordinal: usize,
    ) -> Self {
        let offset = view.field_offset(index, ordinal);
        Self {
            name: ResolvedName::new(view, md, field.type_index),
            offset,
            layout: view.field_layout(owner, sizes, field, offset),
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ResolvedName<'a> {
    pub(super) type_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) type_error: Option<&'static str>,
}

impl<'a> ResolvedName<'a> {
    pub(super) fn new(view: &'a RuntimeView<'_>, md: &Metadata, index: i32) -> Self {
        match view.resolved_name_ref(md, index) {
            Ok(name) => Self {
                type_name: Some(name),
                type_error: None,
            },
            Err(reason) => Self {
                type_name: None,
                type_error: Some(reason),
            },
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DumpMethod<'a> {
    name: &'a str,
    parameter_count: u16,
    return_type_index: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    return_parameter_token: Option<u32>,
    token: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    binding: Option<MethodBinding<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MethodBinding<'a> {
    pub(super) return_type: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) return_type_error: Option<&'static str>,
    pub(super) parameters: Parameters<'a>,
    pub(super) rva: Option<u32>,
    pub(super) unavailable: Option<&'static str>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DumpParameter<'a> {
    name: &'a str,
    type_index: i32,
    #[serde(flatten)]
    resolved: ResolvedName<'a>,
}

pub(super) struct Parameters<'a> {
    md: &'a Metadata,
    view: &'a RuntimeView<'a>,
    items: &'a [il2cpp_metadata::ParameterDef],
}

impl Parameters<'_> {
    fn iter(&self) -> impl Iterator<Item = DumpParameter<'_>> {
        self.items.iter().map(|p| DumpParameter {
            name: self.md.parameter_name(p),
            type_index: p.type_index,
            resolved: ResolvedName::new(self.view, self.md, p.type_index),
        })
    }
}

impl serde::Serialize for Parameters<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

// 序列化时遍历原始表，避免先为大类型收集整批字段和方法绑定。
struct Rows<I>(I);

impl<I: Iterator + Clone> serde::Serialize for Rows<I>
where
    I::Item: serde::Serialize,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.clone())
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DumpType<'a, F, M> {
    field_start: i32,
    fields: F,
    flags: u32,
    full_name: &'a str,
    index: usize,
    method_start: i32,
    methods: M,
    name: &'a str,
    namespace: &'a str,
    token: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    binding: Option<TypeBinding<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TypeBinding<'a> {
    pub(super) sizes: Option<il2cpp_metadata::TypeDefinitionSizes>,
    pub(super) parent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_error: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size_error: Option<&'static str>,
    #[serde(flatten)]
    pub(super) resolved: ResolvedName<'a>,
}

impl<'a> TypeBinding<'a> {
    pub(super) fn resolve(
        view: &'a RuntimeView<'_>,
        md: &Metadata,
        ty: &TypeDef,
        sizes: Option<il2cpp_metadata::TypeDefinitionSizes>,
    ) -> Self {
        let parent =
            (ty.parent_type_index != -1).then(|| ResolvedName::new(view, md, ty.parent_type_index));
        Self {
            sizes,
            size_error: sizes.is_none().then_some("size_missing"),
            parent_error: parent.as_ref().and_then(|p| p.type_error),
            parent: parent.and_then(|p| p.type_name),
            resolved: ResolvedName::new(view, md, ty.byval_type_index),
        }
    }
}

impl<'a> MethodBinding<'a> {
    pub(super) fn resolve(
        view: &'a RuntimeView<'_>,
        md: &'a Metadata,
        method: &il2cpp_metadata::MethodDef,
        index: usize,
    ) -> Self {
        let body = view.method_binding(md, index);
        let ret = ResolvedName::new(view, md, method.return_type);
        Self {
            return_type: ret.type_name,
            return_type_error: ret.type_error,
            parameters: Parameters {
                md,
                view,
                items: md.parameters_of(method),
            },
            rva: body.ok(),
            unavailable: body.err(),
        }
    }

    pub(super) fn signature(&self, name: &str) -> String {
        let mut text = format!("{} {name}(", self.return_type.unwrap_or("<unresolved>"));
        for (i, p) in self.parameters.iter().enumerate() {
            if i != 0 {
                text.push_str(", ");
            }
            text.push_str(p.resolved.type_name.unwrap_or("<unresolved>"));
            text.push(' ');
            text.push_str(p.name);
        }
        text.push(')');
        text
    }
}

pub(super) fn dump(
    md: &Metadata,
    out: &Path,
    limit: Option<usize>,
    view: Option<&RuntimeView<'_>>,
    progress: bool,
) -> Result<()> {
    use std::io::{BufWriter, Write};

    let take = limit.unwrap_or(md.types().len()).min(md.types().len());
    let file = std::fs::File::create(out).with_context(|| format!("创建 {}", out.display()))?;
    let mut writer = BufWriter::with_capacity(1 << 20, file);

    let images: Vec<_> = md
        .images()
        .iter()
        .map(|img| {
            serde_json::json!({
                "name": md.strings().get_lossy(img.name_index),
                "typeStart": img.type_start,
                "typeCount": img.type_count,
                "token": img.token,
            })
        })
        .collect();
    write!(
        writer,
        "{{\n  \"version\": {},\n  \"fileSize\": {},\n  \"images\": ",
        md.version(),
        md.data().len()
    )?;
    serde_json::to_writer(&mut writer, &images)?;
    if let Some(view) = view {
        writer.write_all(b",\n  \"modules\": ")?;
        serde_json::to_writer(&mut writer, view.modules())?;
        writer.write_all(b",\n  \"moduleIssues\": ")?;
        serde_json::to_writer(&mut writer, view.module_issues())?;
    }
    write!(
        writer,
        ",\n  \"typeCount\": {},\n  \"exportedTypes\": {},\n  \"types\": [",
        md.types().len(),
        take
    )?;

    let mut full_name = String::new();
    let pool = md.strings();
    for (idx, ty) in md.types().iter().enumerate().take(take) {
        export::progress(progress, idx, take, idx);
        if idx > 0 {
            writer.write_all(b",\n")?;
        }
        let sizes = view.and_then(|v| v.type_sizes(idx));
        let fields = Rows(md.fields_of(ty).iter().enumerate().map(|(j, f)| DumpField {
            binding: view.map(|v| FieldBinding::resolve(v, md, ty, sizes, f, idx, j)),
            name: md.field_name(f),
            token: f.token,
            type_index: f.type_index,
        }));
        let methods = Rows(
            md.methods_of(ty)
                .iter()
                .enumerate()
                .map(|(j, m)| DumpMethod {
                    binding: view
                        .map(|v| MethodBinding::resolve(v, md, m, ty.method_start as usize + j)),
                    name: md.method_name(m),
                    parameter_count: m.parameter_count,
                    return_type_index: m.return_type,
                    return_parameter_token: m.return_parameter_token,
                    token: m.token,
                }),
        );
        let namespace = pool.get_lossy_ref(ty.namespace_index);
        format_full_name(
            &mut full_name,
            &namespace,
            &pool.get_lossy_ref(ty.name_index),
        );
        let doc = DumpType {
            binding: view.map(|v| TypeBinding::resolve(v, md, ty, sizes)),
            field_start: ty.field_start,
            fields,
            flags: ty.flags,
            full_name: &full_name,
            index: idx,
            method_start: ty.method_start,
            methods,
            name: md.type_name(ty),
            namespace: &namespace,
            token: ty.token,
        };
        serde_json::to_writer(&mut writer, &doc)?;
    }
    writer.write_all(b"\n  ]\n}\n")?;
    writer.flush()?;
    export::progress(progress, take, take, take);
    dtnext_log::diagnostic!("已导出 {take} 个类型到 {}", out.display());
    Ok(())
}
