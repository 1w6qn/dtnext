//! 元数据加载器与查询接口。
//!
//! [`Metadata`] 持有整个文件字节与解析后的各区段；查询方法负责把原始下标翻译成
//! 名字/区间。加载时会做结构完整性校验（区段长度能整除记录大小、成员区间不越界、
//! 计数总和与区段长度一致），避免把错位的数据静默当成有效结果。

use crate::error::{Error, Result};
use crate::header::Header;
use crate::index::{full_names, NameIndex};
use crate::model::{
    Assembly, AssemblyName, EventDef, FieldDef, GenericContainer, GenericParameter, Image,
    MethodDef, ParameterDef, PropertyDef, TypeDef,
};
use crate::strings::StringPool;
use serde::Serialize;
use std::path::Path;
use std::sync::OnceLock;

/// 版本 29 的 `Il2CppImageDefinition` 字节数。
pub const IMAGE_SIZE: usize = 40;
/// 版本 29 的 `Il2CppAssemblyDefinition` 字节数。
pub const ASSEMBLY_SIZE: usize = 64;
/// 版本 29 的 `Il2CppTypeDefinition` 字节数（含 4 字节未识别字段）。
pub const TYPE_DEF_SIZE: usize = 92;
/// 版本 29 的 `Il2CppMethodDefinition` 字节数。
pub const METHOD_DEF_SIZE: usize = 32;
/// 版本 29 的 `Il2CppFieldDefinition` 字节数。
pub const FIELD_DEF_SIZE: usize = 12;
/// 版本 29 的 `Il2CppParameterDefinition` 字节数。
pub const PARAMETER_DEF_SIZE: usize = 12;
/// 版本 29 的 `Il2CppPropertyDefinition` 字节数。
pub const PROPERTY_DEF_SIZE: usize = 20;
/// 版本 29 的 `Il2CppEventDefinition` 字节数。
pub const EVENT_DEF_SIZE: usize = 24;
/// 版本 29 的 `Il2CppGenericContainer` 字节数。
pub const GENERIC_CONTAINER_SIZE: usize = 16;
/// 版本 29 的 `Il2CppGenericParameter` 字节数。
pub const GENERIC_PARAMETER_SIZE: usize = 16;
/// 版本 29 的 `Il2CppStringLiteral` 字节数。
pub const STRING_LITERAL_SIZE: usize = 8;

/// 一个托管字符串字面量。
#[derive(Debug, Clone, Serialize)]
pub struct StringLiteral {
    /// 字节长度（不是字符数）。
    pub length: u32,
    /// 在 `stringLiteralData` 区段里的偏移。
    pub data_index: i32,
}

/// 元数据总览，供 `info` 命令与测试使用。
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub version: i32,
    pub file_size: usize,
    pub header_size: usize,
    pub images: usize,
    pub assemblies: usize,
    pub types: usize,
    pub methods: usize,
    pub fields: usize,
    pub parameters: usize,
    pub properties: usize,
    pub events: usize,
    pub generic_containers: usize,
    pub generic_parameters: usize,
    pub string_pool_bytes: usize,
}

/// 解析后的 `global-metadata.dat`。
pub struct Metadata {
    data: Vec<u8>,
    header: Header,
    images: Vec<Image>,
    assemblies: Vec<Assembly>,
    types: Vec<TypeDef>,
    methods: Vec<MethodDef>,
    fields: Vec<FieldDef>,
    parameters: Vec<ParameterDef>,
    properties: Vec<PropertyDef>,
    events: Vec<EventDef>,
    generic_containers: Vec<GenericContainer>,
    generic_parameters: Vec<GenericParameter>,
    string_literals: Vec<StringLiteral>,
    literal_data_range: (usize, usize),
    by_full_name: OnceLock<NameIndex>,
    pub(crate) persistent: Option<crate::cache::PersistentIndex>,
}

impl std::fmt::Debug for Metadata {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Metadata")
            .field("version", &self.version())
            .field("file_size", &self.data.len())
            .field("images", &self.images.len())
            .field("types", &self.types.len())
            .field("methods", &self.methods.len())
            .field("fields", &self.fields.len())
            .finish_non_exhaustive()
    }
}

impl Metadata {
    /// 从文件打开并解析。
    pub fn open(path: impl AsRef<Path>) -> Result<Metadata> {
        let path = path.as_ref();
        let data = std::fs::read(path).map_err(|source| Error::Io {
            path: path.display().to_string(),
            source,
        })?;
        Self::from_bytes(data)
    }

    /// 从内存字节解析。
    pub fn from_bytes(data: Vec<u8>) -> Result<Metadata> {
        let header = Header::parse(&data)?;

        let images = parse_records(
            "images",
            header.bytes(&data, "images").unwrap_or(&[]),
            IMAGE_SIZE,
            |b| Image {
                name_index: u32_at(b, 0),
                assembly_index: i32_at(b, 4),
                type_start: i32_at(b, 8),
                type_count: u32_at(b, 12),
                exported_type_start: i32_at(b, 16),
                exported_type_count: u32_at(b, 20),
                entry_point_index: i32_at(b, 24),
                token: u32_at(b, 28),
                custom_attribute_start: i32_at(b, 32),
                custom_attribute_count: u32_at(b, 36),
            },
        )?;

        let assemblies = parse_records(
            "assemblies",
            header.bytes(&data, "assemblies").unwrap_or(&[]),
            ASSEMBLY_SIZE,
            |b| Assembly {
                image_index: i32_at(b, 0),
                token: u32_at(b, 4),
                referenced_assembly_start: i32_at(b, 8),
                referenced_assembly_count: i32_at(b, 12),
                name: AssemblyName {
                    name_index: u32_at(b, 16),
                    culture_index: u32_at(b, 20),
                    public_key_index: u32_at(b, 24),
                    hash_alg: u32_at(b, 28),
                    hash_len: i32_at(b, 32),
                    flags: u32_at(b, 36),
                    major: i32_at(b, 40),
                    minor: i32_at(b, 44),
                    build: i32_at(b, 48),
                    revision: i32_at(b, 52),
                    public_key_token: b[56..64].try_into().expect("8 bytes"),
                },
            },
        )?;

        // 标准 v29/v31 定义宽 88 字节。PC v29 样本在计数前额外存放一个字。
        // 以镜像声明的类型总数消歧，不对能被两个宽度整除的表猜测布局。
        let type_table = header.bytes(&data, "typeDefinitions").unwrap_or_default();
        let declared = images
            .iter()
            .try_fold(0usize, |n, img| n.checked_add(img.type_count as usize))
            .unwrap_or(usize::MAX);
        let type_size = if declared.checked_mul(88) == Some(type_table.len()) {
            88
        } else if header.version == 29
            && declared.checked_mul(TYPE_DEF_SIZE) == Some(type_table.len())
        {
            TYPE_DEF_SIZE
        } else {
            return Err(Error::TypeTableSize {
                version: header.version,
                bytes: type_table.len(),
                types: declared,
            });
        };
        let extra = type_size - 88;
        let types = parse_records("typeDefinitions", type_table, type_size, |b| TypeDef {
            name_index: u32_at(b, 0),
            namespace_index: u32_at(b, 4),
            byval_type_index: i32_at(b, 8),
            declaring_type_index: i32_at(b, 12),
            parent_type_index: i32_at(b, 16),
            element_type_index: i32_at(b, 20),
            generic_container_index: i32_at(b, 24),
            flags: u32_at(b, 28),
            field_start: i32_at(b, 32),
            method_start: i32_at(b, 36),
            event_start: i32_at(b, 40),
            property_start: i32_at(b, 44),
            nested_types_start: i32_at(b, 48),
            interfaces_start: i32_at(b, 52),
            vtable_start: i32_at(b, 56),
            interface_offsets_start: i32_at(b, 60),
            reserved: if extra == 0 { 0 } else { u32_at(b, 64) },
            method_count: u16_at(b, 64 + extra),
            property_count: u16_at(b, 66 + extra),
            field_count: u16_at(b, 68 + extra),
            event_count: u16_at(b, 70 + extra),
            nested_type_count: u16_at(b, 72 + extra),
            vtable_count: u16_at(b, 74 + extra),
            interfaces_count: u16_at(b, 76 + extra),
            interface_offsets_count: u16_at(b, 78 + extra),
            bitfield: u32_at(b, 80 + extra),
            token: u32_at(b, 84 + extra),
        })?;

        let token_size = if header.version == 31 { 4 } else { 0 };
        let methods = parse_records(
            "methods",
            header.bytes(&data, "methods").unwrap_or(&[]),
            METHOD_DEF_SIZE + token_size,
            |b| MethodDef {
                name_index: u32_at(b, 0),
                declaring_type: i32_at(b, 4),
                return_type: i32_at(b, 8),
                return_parameter_token: (token_size != 0).then(|| u32_at(b, 12)),
                parameter_start: i32_at(b, 12 + token_size),
                generic_container: i32_at(b, 16 + token_size),
                token: u32_at(b, 20 + token_size),
                flags: u16_at(b, 24 + token_size),
                iflags: u16_at(b, 26 + token_size),
                slot: u16_at(b, 28 + token_size),
                parameter_count: u16_at(b, 30 + token_size),
            },
        )?;

        let fields = parse_records(
            "fields",
            header.bytes(&data, "fields").unwrap_or(&[]),
            FIELD_DEF_SIZE,
            |b| FieldDef {
                name_index: u32_at(b, 0),
                type_index: i32_at(b, 4),
                token: u32_at(b, 8),
            },
        )?;

        let parameters = parse_records(
            "parameters",
            header.bytes(&data, "parameters").unwrap_or(&[]),
            PARAMETER_DEF_SIZE,
            |b| ParameterDef {
                name_index: u32_at(b, 0),
                token: u32_at(b, 4),
                type_index: i32_at(b, 8),
            },
        )?;

        let properties = parse_records(
            "properties",
            header.bytes(&data, "properties").unwrap_or(&[]),
            PROPERTY_DEF_SIZE,
            |b| PropertyDef {
                name_index: u32_at(b, 0),
                get: i32_at(b, 4),
                set: i32_at(b, 8),
                attrs: u32_at(b, 12),
                token: u32_at(b, 16),
            },
        )?;

        let events = parse_records(
            "events",
            header.bytes(&data, "events").unwrap_or(&[]),
            EVENT_DEF_SIZE,
            |b| EventDef {
                name_index: u32_at(b, 0),
                type_index: i32_at(b, 4),
                add: i32_at(b, 8),
                remove: i32_at(b, 12),
                raise: i32_at(b, 16),
                token: u32_at(b, 20),
            },
        )?;

        let generic_containers = parse_records(
            "genericContainers",
            header.bytes(&data, "genericContainers").unwrap_or(&[]),
            GENERIC_CONTAINER_SIZE,
            |b| GenericContainer {
                owner_index: i32_at(b, 0),
                type_argc: i32_at(b, 4),
                is_method: i32_at(b, 8),
                generic_parameter_start: i32_at(b, 12),
            },
        )?;

        let generic_parameters = parse_records(
            "genericParameters",
            header.bytes(&data, "genericParameters").unwrap_or(&[]),
            GENERIC_PARAMETER_SIZE,
            |b| GenericParameter {
                owner_index: i32_at(b, 0),
                name_index: u32_at(b, 4),
                constraints_start: i16_at(b, 8),
                constraints_count: i16_at(b, 10),
                num: u16_at(b, 12),
                flags: u16_at(b, 14),
            },
        )?;

        let string_literals = parse_records(
            "stringLiteral",
            header.bytes(&data, "stringLiteral").unwrap_or(&[]),
            STRING_LITERAL_SIZE,
            |b| StringLiteral {
                length: u32_at(b, 0),
                data_index: i32_at(b, 4),
            },
        )?;
        let literal_section = header.section("stringLiteralData");
        let literal_data_range = literal_section
            .map(|s| (s.offset, s.end()))
            .unwrap_or((0, 0));

        // 区段结构校验：记录区间必须落在对应数组里。
        for (i, t) in types.iter().enumerate() {
            if t.method_count > 0 {
                let start = t.method_start;
                if start < 0 || start as usize + t.method_count as usize > methods.len() {
                    return Err(Error::BadMethodRange {
                        index: i,
                        start,
                        count: t.method_count as usize,
                        methods: methods.len(),
                    });
                }
            }
            if t.field_count > 0 {
                let start = t.field_start;
                if start < 0 || start as usize + t.field_count as usize > fields.len() {
                    return Err(Error::BadFieldRange {
                        index: i,
                        start,
                        count: t.field_count as usize,
                        fields: fields.len(),
                    });
                }
            }
        }

        Ok(Metadata {
            data,
            header,
            images,
            assemblies,
            types,
            methods,
            fields,
            parameters,
            properties,
            events,
            generic_containers,
            generic_parameters,
            string_literals,
            literal_data_range,
            by_full_name: OnceLock::new(),
            persistent: None,
        })
    }

    /// 元数据版本。
    pub fn version(&self) -> i32 {
        self.header.version
    }

    /// 装入可选的全名索引，返回已有缓存是否有效。
    pub fn use_cache(&mut self, dir: &Path) -> anyhow::Result<bool> {
        let (index, hit) = crate::cache::load(self, dir)?;
        self.persistent = Some(index);
        Ok(hit)
    }

    /// 按区段名返回已校验范围的原始字节。
    pub fn section_bytes(&self, name: &str) -> Option<&[u8]> {
        self.header.bytes(&self.data, name)
    }

    /// 按文件头顺序返回各区段。
    pub fn sections(&self) -> &[crate::header::Section] {
        &self.header.sections
    }

    /// 原始文件字节。
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// 字符串池视图。
    pub fn strings(&self) -> StringPool<'_> {
        let bytes = self
            .header
            .bytes(&self.data, "string")
            .expect("string 区段已校验");
        StringPool::new(bytes)
    }

    /// 取字符串。
    pub fn string(&self, index: u32) -> Result<&str> {
        self.strings().get(index)
    }

    pub fn images(&self) -> &[Image] {
        &self.images
    }

    pub fn assemblies(&self) -> &[Assembly] {
        &self.assemblies
    }

    pub fn types(&self) -> &[TypeDef] {
        &self.types
    }

    pub fn methods(&self) -> &[MethodDef] {
        &self.methods
    }

    pub fn fields(&self) -> &[FieldDef] {
        &self.fields
    }

    pub fn parameters(&self) -> &[ParameterDef] {
        &self.parameters
    }

    pub fn properties(&self) -> &[PropertyDef] {
        &self.properties
    }

    pub fn events(&self) -> &[EventDef] {
        &self.events
    }

    pub fn generic_containers(&self) -> &[GenericContainer] {
        &self.generic_containers
    }

    pub fn generic_parameters(&self) -> &[GenericParameter] {
        &self.generic_parameters
    }

    pub fn string_literals(&self) -> &[StringLiteral] {
        &self.string_literals
    }

    /// 字面量数据区段（`stringLiteralData`）。
    pub fn literal_data(&self) -> &[u8] {
        let (start, end) = self.literal_data_range;
        &self.data[start..end]
    }

    /// 取字符串字面量内容（按 UTF-8 宽松解码）。
    pub fn string_literal(&self, literal: &StringLiteral) -> Option<&str> {
        let start = literal.data_index.max(0) as usize;
        let end = start.checked_add(literal.length as usize)?;
        let data = self.literal_data();
        if end > data.len() {
            return None;
        }
        std::str::from_utf8(&data[start..end]).ok()
    }

    /// 类型名（不含命名空间）。
    pub fn type_name(&self, ty: &TypeDef) -> &str {
        self.strings()
            .get_opt(ty.name_index)
            .unwrap_or("<bad string>")
    }

    /// 类型全名：有命名空间时是 `Namespace.Name`，否则就是 `Name`。
    pub fn type_full_name(&self, ty: &TypeDef) -> String {
        let name = self.strings().get_lossy(ty.name_index);
        let ns = self.strings().get_lossy(ty.namespace_index);
        if ns.is_empty() {
            name
        } else {
            format!("{ns}.{name}")
        }
    }

    /// 按类型名取所属镜像。
    pub fn image_of_type_index(&self, type_index: usize) -> Option<&Image> {
        let idx = i32::try_from(type_index).ok()?;
        self.images.iter().find(|img| {
            img.type_start >= 0
                && idx >= img.type_start
                && ((idx - img.type_start) as u32) < img.type_count
        })
    }

    /// 按镜像名取镜像。
    pub fn image_by_name(&self, name: &str) -> Option<&Image> {
        self.images
            .iter()
            .find(|img| self.strings().get_lossy(img.name_index) == name)
    }

    /// 程序集名。
    pub fn assembly_name(&self, asm: &Assembly) -> String {
        self.strings().get_lossy(asm.name.name_index)
    }

    /// 类型定义的字段（空区间返回空切片）。
    pub fn fields_of(&self, ty: &TypeDef) -> &[FieldDef] {
        if ty.field_count == 0 || ty.field_start < 0 {
            return &[];
        }
        let start = ty.field_start as usize;
        let end = start + ty.field_count as usize;
        &self.fields[start..end]
    }

    /// 类型定义的方法（空区间返回空切片）。
    pub fn methods_of(&self, ty: &TypeDef) -> &[MethodDef] {
        if ty.method_count == 0 || ty.method_start < 0 {
            return &[];
        }
        let start = ty.method_start as usize;
        let end = start + ty.method_count as usize;
        &self.methods[start..end]
    }

    /// 方法参数。
    pub fn parameters_of(&self, method: &MethodDef) -> &[ParameterDef] {
        if method.parameter_count == 0 || method.parameter_start < 0 {
            return &[];
        }
        let start = method.parameter_start as usize;
        let end = start + method.parameter_count as usize;
        &self.parameters[start.min(self.parameters.len())..end.min(self.parameters.len())]
    }

    /// 类型的属性。
    pub fn properties_of(&self, ty: &TypeDef) -> &[PropertyDef] {
        if ty.property_count == 0 || ty.property_start < 0 {
            return &[];
        }
        let start = ty.property_start as usize;
        let end = start + ty.property_count as usize;
        &self.properties[start.min(self.properties.len())..end.min(self.properties.len())]
    }

    /// 类型的事件。
    pub fn events_of(&self, ty: &TypeDef) -> &[EventDef] {
        if ty.event_count == 0 || ty.event_start < 0 {
            return &[];
        }
        let start = ty.event_start as usize;
        let end = start + ty.event_count as usize;
        &self.events[start.min(self.events.len())..end.min(self.events.len())]
    }

    fn full_name_index(&self) -> &NameIndex {
        self.by_full_name
            .get_or_init(|| full_names(self.strings(), &self.types, None))
    }

    /// 按全名精确查类型（重复时返回第一个）。
    pub fn find_type(&self, full_name: &str) -> Option<&TypeDef> {
        self.find_type_index(full_name).map(|i| &self.types[i])
    }

    /// 按全名精确查类型的下标（`types()` 里的位置，供 `RuntimeView` 按下标取大小/偏移）。
    pub fn find_type_index(&self, full_name: &str) -> Option<usize> {
        if let Some(cache) = &self.persistent {
            return cache.lookup(self, full_name).into_iter().next();
        }
        self.full_name_index()
            .get(full_name)
            .and_then(|idxs| idxs.first().copied())
    }

    /// 按全名精确查所有重名类型（跨镜像）。
    pub fn find_types_exact(&self, full_name: &str) -> Vec<&TypeDef> {
        if let Some(cache) = &self.persistent {
            return cache
                .lookup(self, full_name)
                .into_iter()
                .map(|i| &self.types[i])
                .collect();
        }
        self.full_name_index()
            .get(full_name)
            .map(|idxs| idxs.iter().map(|&i| &self.types[i]).collect())
            .unwrap_or_default()
    }

    /// 类型全名包含 `needle`（大小写不敏感）的所有类型。
    pub fn find_types(&self, needle: &str) -> Vec<&TypeDef> {
        let needle = needle.to_ascii_lowercase();
        self.types
            .iter()
            .filter(|ty| {
                self.type_full_name(ty)
                    .to_ascii_lowercase()
                    .contains(&needle)
            })
            .collect()
    }

    /// 方法名包含 `needle`（大小写不敏感）的所有方法（可限定类型）。
    pub fn find_methods<'a>(&'a self, needle: &str, ty: Option<&'a TypeDef>) -> Vec<MethodRef<'a>> {
        let needle = needle.to_ascii_lowercase();
        let mut out = Vec::new();
        match ty {
            Some(declaring_type) => {
                for method in self.methods_of(declaring_type) {
                    if self
                        .method_name(method)
                        .to_ascii_lowercase()
                        .contains(&needle)
                    {
                        out.push(MethodRef {
                            declaring_type,
                            method,
                        });
                    }
                }
            }
            None => {
                for declaring_type in &self.types {
                    for method in self.methods_of(declaring_type) {
                        if self
                            .method_name(method)
                            .to_ascii_lowercase()
                            .contains(&needle)
                        {
                            out.push(MethodRef {
                                declaring_type,
                                method,
                            });
                        }
                    }
                }
            }
        }
        out
    }

    /// 字段名包含 `needle`（大小写不敏感）的所有字段（可限定类型）。
    pub fn find_fields<'a>(&'a self, needle: &str, ty: Option<&'a TypeDef>) -> Vec<FieldRef<'a>> {
        let needle = needle.to_ascii_lowercase();
        let mut out = Vec::new();
        match ty {
            Some(declaring_type) => {
                for field in self.fields_of(declaring_type) {
                    if self
                        .field_name(field)
                        .to_ascii_lowercase()
                        .contains(&needle)
                    {
                        out.push(FieldRef {
                            declaring_type,
                            field,
                        });
                    }
                }
            }
            None => {
                for declaring_type in &self.types {
                    for field in self.fields_of(declaring_type) {
                        if self
                            .field_name(field)
                            .to_ascii_lowercase()
                            .contains(&needle)
                        {
                            out.push(FieldRef {
                                declaring_type,
                                field,
                            });
                        }
                    }
                }
            }
        }
        out
    }

    /// 方法名。
    pub fn method_name(&self, method: &MethodDef) -> &str {
        self.strings()
            .get_opt(method.name_index)
            .unwrap_or("<bad string>")
    }

    /// 字段名。
    pub fn field_name(&self, field: &FieldDef) -> &str {
        self.strings()
            .get_opt(field.name_index)
            .unwrap_or("<bad string>")
    }

    /// 参数名。
    pub fn parameter_name(&self, param: &ParameterDef) -> &str {
        self.strings()
            .get_opt(param.name_index)
            .unwrap_or("<bad string>")
    }

    /// 属性名。
    pub fn property_name(&self, prop: &PropertyDef) -> &str {
        self.strings()
            .get_opt(prop.name_index)
            .unwrap_or("<bad string>")
    }

    /// 事件名。
    pub fn event_name(&self, event: &EventDef) -> &str {
        self.strings()
            .get_opt(event.name_index)
            .unwrap_or("<bad string>")
    }

    /// 元数据里引用到的最大 `Il2CppType` 下标 + 1（即 `types` 表大小的下界）。
    ///
    /// `Il2CppType` 表还可能包含元数据没直接引用到的条目（泛型实例、数组类型等），
    /// 所以真实 `typesCount` 只会大于等于这个值。
    pub fn max_type_index_plus_one(&self) -> i32 {
        let mut max = 0i32;
        for ty in &self.types {
            for idx in [
                ty.byval_type_index,
                ty.declaring_type_index,
                ty.parent_type_index,
                ty.element_type_index,
            ] {
                max = max.max(idx.saturating_add(1));
            }
        }
        for field in &self.fields {
            max = max.max(field.type_index.saturating_add(1));
        }
        for method in &self.methods {
            max = max.max(method.return_type.saturating_add(1));
        }
        for param in &self.parameters {
            max = max.max(param.type_index.saturating_add(1));
        }
        for event in &self.events {
            max = max.max(event.type_index.saturating_add(1));
        }
        max
    }

    /// 类型总览。
    pub fn summary(&self) -> Summary {
        Summary {
            version: self.version(),
            file_size: self.data.len(),
            header_size: 8 + self.header.sections.len() * 8,
            images: self.images.len(),
            assemblies: self.assemblies.len(),
            types: self.types.len(),
            methods: self.methods.len(),
            fields: self.fields.len(),
            parameters: self.parameters.len(),
            properties: self.properties.len(),
            events: self.events.len(),
            generic_containers: self.generic_containers.len(),
            generic_parameters: self.generic_parameters.len(),
            string_pool_bytes: self.strings().len(),
        }
    }

    /// 一致性自检：返回发现的问题（空表示通过）。
    ///
    /// 覆盖：
    /// * 每个类型 token 是否满足 IL2CPP 约定：高字节 `0x02`（TypeDef 表），
    ///   低 24 位是「在所属镜像内的序号 + 1」；
    /// * 类型/方法/字段计数总和是否与区段容量一致；
    /// * 每个类型的字段/方法区间是否落在数组内（加载时已强制）。
    pub fn validate(&self) -> Vec<String> {
        let mut issues = Vec::new();
        let field_sum: usize = self.types.iter().map(|t| t.field_count as usize).sum();
        let method_sum: usize = self.types.iter().map(|t| t.method_count as usize).sum();
        if field_sum != self.fields.len() {
            issues.push(format!(
                "字段计数总和 {field_sum} != fields 区段记录数 {}",
                self.fields.len()
            ));
        }
        if method_sum != self.methods.len() {
            issues.push(format!(
                "方法计数总和 {method_sum} != methods 区段记录数 {}",
                self.methods.len()
            ));
        }
        let mut bad_table = 0usize;
        let mut bad_row = 0usize;
        // 每个镜像内 token 低位应互不重复且落在 1..=type_count。
        let mut rows_by_image: Vec<std::collections::HashSet<u32>> = (0..self.images.len())
            .map(|_| std::collections::HashSet::new())
            .collect();
        for (idx, ty) in self.types.iter().enumerate() {
            if (ty.token >> 24) != 0x02 {
                bad_table += 1;
                continue;
            }
            let Some(img_pos) = self.images.iter().position(|img| {
                img.type_start >= 0
                    && idx as i32 >= img.type_start
                    && ((idx as i32 - img.type_start) as u32) < img.type_count
            }) else {
                continue;
            };
            let row = ty.token & 0x00ff_ffff;
            let count = self.images[img_pos].type_count;
            if row == 0 || row > count {
                bad_row += 1;
            } else if !rows_by_image[img_pos].insert(row) {
                bad_row += 1;
            }
        }
        if bad_table > 0 {
            issues.push(format!("{bad_table} 个类型的 token 高字节不是 0x02"));
        }
        if bad_row > 0 {
            issues.push(format!(
                "{bad_row} 个类型的 token 低位越界或在同一镜像内重复"
            ));
        }
        issues
    }
}

/// 方法引用：方法本身 + 声明类型。
#[derive(Debug, Clone, Copy)]
pub struct MethodRef<'a> {
    pub declaring_type: &'a TypeDef,
    pub method: &'a MethodDef,
}

/// 字段引用：字段本身 + 声明类型。
#[derive(Debug, Clone, Copy)]
pub struct FieldRef<'a> {
    pub declaring_type: &'a TypeDef,
    pub field: &'a FieldDef,
}

fn parse_records<T>(
    name: &'static str,
    bytes: &[u8],
    elem_size: usize,
    mut parse: impl FnMut(&[u8]) -> T,
) -> Result<Vec<T>> {
    if bytes.len() % elem_size != 0 {
        return Err(Error::MisalignedSection {
            name,
            size: bytes.len(),
            elem: elem_size,
        });
    }
    Ok(bytes.chunks_exact(elem_size).map(&mut parse).collect())
}

fn u16_at(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes(b[off..off + 2].try_into().expect("u16"))
}

fn i16_at(b: &[u8], off: usize) -> i16 {
    i16::from_le_bytes(b[off..off + 2].try_into().expect("i16"))
}

fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().expect("u32"))
}

fn i32_at(b: &[u8], off: usize) -> i32 {
    i32::from_le_bytes(b[off..off + 4].try_into().expect("i32"))
}
