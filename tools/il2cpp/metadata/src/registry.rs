//! 把元数据下标绑定到 `GameAssembly.dll`：定位 `Il2CppMetadataRegistration`，
//! 解析 `Il2CppType`、字段偏移与类型尺寸。
//!
//! # 为什么能在磁盘上做
//!
//! IL2CPP 的元数据注册表（`s_Il2CppMetadataRegistration`）是 DLL 的一个全局结构，
//! 指向几张表：
//!
//! ```text
//! +0   genericClassesCount      +8   Il2CppGenericClass**  genericClasses
//! +16  genericInstsCount        +24  Il2CppGenericInst**   genericInsts
//! +32  genericMethodTableCount  +40  ...                   genericMethodTable
//! +48  typesCount               +56  Il2CppType**          types
//! +64  methodSpecsCount         +72  Il2CppMethodSpec*     methodSpecs
//! +80  fieldOffsetsCount        +88  int32_t**             fieldOffsets
//! +96  typeDefinitionsSizesCount+104 Il2CppTypeDefinitionSizes** typeDefinitionsSizes
//! +112 metadataUsagesCount      +120 void**                metadataUsages
//! ```
//!
//! 文件里的指针是「首选 ImageBase + RVA」，减掉基址就能换回 RVA。两个计数
//! （`fieldOffsetsCount`、`typeDefinitionsSizesCount`）必须精确等于元数据里的
//! 类型数；`typesCount` 不小于元数据引用的最大类型下标。这三条约束足以在
//! 200 MB 的 DLL 里唯一定位结构，不需要符号或运行时。
//!
//! # 已验证的语义
//!
//! * `types[i]` 是**指针数组**（`Il2CppType**`），每个元素指向 16 字节的
//!   `Il2CppType`；
//! * 对 `IL2CPP_TYPE_CLASS` / `IL2CPP_TYPE_VALUETYPE`，`Il2CppType.data` 在
//!   磁盘上是 **typeDefinitionIndex**（不是类指针）；
//! * `fieldOffsets[typeIndex]` 指向该类型字段偏移数组，按字段声明顺序；
//! * `typeDefinitionsSizes[typeIndex]` 指向
//!   `{ instance_size, native_size, static_fields_size, thread_static_fields_size }`。

use crate::error::{Error, Result};
use crate::metadata::Metadata;
use crate::pe::PeFile;
use serde::Serialize;
use std::cell::OnceCell;
use std::collections::HashMap;

/// `Il2CppMetadataRegistration` 在 x64 下的字节数。
pub const METADATA_REGISTRATION_SIZE: usize = 128;

/// `Il2CppType` 在 x64 下的字节数。
pub const IL2CPP_TYPE_SIZE: usize = 16;

/// 类型种类（`Il2CppType.type` 的枚举值）。
pub mod type_kind {
    pub const VOID: u8 = 0x01;
    pub const BOOLEAN: u8 = 0x02;
    pub const CHAR: u8 = 0x03;
    pub const I1: u8 = 0x04;
    pub const U1: u8 = 0x05;
    pub const I2: u8 = 0x06;
    pub const U2: u8 = 0x07;
    pub const I4: u8 = 0x08;
    pub const U4: u8 = 0x09;
    pub const I8: u8 = 0x0a;
    pub const U8: u8 = 0x0b;
    pub const R4: u8 = 0x0c;
    pub const R8: u8 = 0x0d;
    pub const STRING: u8 = 0x0e;
    pub const PTR: u8 = 0x0f;
    pub const BYREF: u8 = 0x10;
    pub const VALUETYPE: u8 = 0x11;
    pub const CLASS: u8 = 0x12;
    pub const VAR: u8 = 0x13;
    pub const ARRAY: u8 = 0x14;
    pub const GENERICINST: u8 = 0x15;
    pub const TYPEDBYREF: u8 = 0x16;
    pub const I: u8 = 0x18;
    pub const U: u8 = 0x19;
    pub const FNPTR: u8 = 0x1b;
    pub const OBJECT: u8 = 0x1c;
    pub const SZARRAY: u8 = 0x1d;
    pub const MVAR: u8 = 0x1e;
    pub const CMOD_REQD: u8 = 0x1f;
    pub const CMOD_OPT: u8 = 0x20;
    pub const INTERNAL: u8 = 0x21;

    /// 名字（未知值返回 `None`）。
    pub fn name(kind: u8) -> Option<&'static str> {
        Some(match kind {
            VOID => "void",
            BOOLEAN => "bool",
            CHAR => "char",
            I1 => "sbyte",
            U1 => "byte",
            I2 => "short",
            U2 => "ushort",
            I4 => "int",
            U4 => "uint",
            I8 => "long",
            U8 => "ulong",
            R4 => "float",
            R8 => "double",
            STRING => "string",
            PTR => "ptr",
            BYREF => "byref",
            VALUETYPE => "valuetype",
            CLASS => "class",
            VAR => "var",
            ARRAY => "array",
            GENERICINST => "genericinst",
            TYPEDBYREF => "typedbyref",
            I => "intptr",
            U => "uintptr",
            FNPTR => "fnptr",
            OBJECT => "object",
            SZARRAY => "szarray",
            MVAR => "mvar",
            CMOD_REQD => "cmod_reqd",
            CMOD_OPT => "cmod_opt",
            INTERNAL => "internal",
            _ => return None,
        })
    }
}

/// `Il2CppType` 在磁盘上的内容。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Il2CppType {
    /// 指向 `Il2CppType` 的 RVA。
    pub rva: u32,
    /// union 的原始 8 字节（类索引 / 指针 / 泛型参数下标）。
    pub data: u64,
    /// `TypeAttributes` 标志。
    pub attrs: u16,
    /// 类型种类，见 [`type_kind`]。
    pub kind: u8,
    /// 修饰符个数（`modreq`/`modopt`）。
    pub num_mods: u8,
}

impl Il2CppType {
    /// 对类/值类型，`data` 里的 typeDefinitionIndex。
    pub fn type_definition_index(&self) -> Option<usize> {
        usize::try_from(self.data & 0xffff_ffff).ok()
    }
}

/// `Il2CppTypeDefinitionSizes`（x64：16 字节）。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct TypeDefinitionSizes {
    pub instance_size: u32,
    pub native_size: u32,
    pub static_fields_size: i32,
    pub thread_static_fields_size: i32,
}

/// 定位到的 `Il2CppMetadataRegistration`。
#[derive(Debug, Clone, Serialize)]
pub struct MetadataRegistration {
    /// 结构在文件里的偏移。
    pub file_offset: usize,
    /// 结构在内存里的 RVA。
    pub rva: u32,
    pub generic_classes_count: u32,
    pub generic_classes_rva: Option<u32>,
    pub generic_insts_count: u32,
    pub generic_insts_rva: Option<u32>,
    pub generic_method_table_count: u32,
    pub generic_method_table_rva: Option<u32>,
    pub types_count: u32,
    pub types_rva: u32,
    /// `types` 数组元素是指针（实测为真）还是内联结构。
    pub types_are_pointers: bool,
    pub method_specs_count: u32,
    pub method_specs_rva: Option<u32>,
    pub field_offsets_count: u32,
    pub field_offsets_rva: u32,
    pub type_definition_sizes_count: u32,
    pub type_definition_sizes_rva: u32,
    pub metadata_usages_count: u64,
    pub metadata_usages_rva: Option<u32>,
}

pub type NameResult = std::result::Result<String, &'static str>;

/// 绑定到某个 DLL 的运行时视图：读 `Il2CppType`、字段偏移、类型尺寸。
pub struct RuntimeView<'a> {
    pe: &'a PeFile,
    reg: MetadataRegistration,
    code: Option<CodeRegistration>,
    modules: Vec<CodeGenModule>,
    module_issues: Vec<ModuleIssue>,
    module_by_type: Vec<Option<usize>>,
    /// `Il2CppType` 的 RVA → `types` 数组下标。`types` 是指针数组时，反查如果
    /// 每次线性扫 13 万个指针会非常慢（`find-fields` 以前就是被这个拖到几分钟）；
    /// 构造时建一次哈希表，之后 O(1)。
    type_rva_map: HashMap<u32, i32>,
    // 只缓存根类型的解析结果，递归时仍独立检查深度与展开预算。
    type_name_cache: Vec<OnceCell<NameResult>>,
}

impl<'a> RuntimeView<'a> {
    /// 在 PE 里定位注册表并构造视图。
    pub fn open(pe: &'a PeFile, metadata: &Metadata) -> Result<RuntimeView<'a>> {
        if metadata.version() != 29 {
            return Err(Error::BadPe {
                reason: "DLL 离线绑定目前只适用于 v29，请移除 --dll 后查询元数据".to_owned(),
            });
        }
        if !pe.is_64() {
            return Err(Error::BadPe {
                reason: "v29 离线绑定需要 64 位 PE".into(),
            });
        }
        let reg = find_metadata_registration(pe, metadata)?;
        let (code, modules, module_issues) = match scan_code(pe, metadata) {
            Some((code, scan)) => (Some(code), scan.modules, scan.issues),
            None => (None, Vec::new(), Vec::new()),
        };
        // 绑定一次类型所属的模块，批量查询方法时无需反复扫描镜像和模块。
        let mut module_by_type = vec![None; metadata.types().len()];
        for module in &modules {
            let Some(image) = module.image_index.and_then(|i| metadata.images().get(i)) else {
                continue;
            };
            if image.type_count == 0 {
                continue;
            }
            let range = usize::try_from(image.type_start).ok().and_then(|start| {
                let end = start.checked_add(image.type_count as usize)?;
                module_by_type.get_mut(start..end)
            });
            let Some(entries) = range else {
                return Err(Error::InvalidMetadataRegistration {
                    offset: module.file_offset,
                    reason: format!("{} 类型范围越界", module.name),
                });
            };
            if entries.iter().any(Option::is_some) {
                return Err(Error::InvalidMetadataRegistration {
                    offset: module.file_offset,
                    reason: format!("{} 类型范围与其他镜像重叠", module.name),
                });
            }
            entries.fill(Some(module.index));
        }
        let mut type_rva_map = HashMap::with_capacity(reg.types_count as usize);
        if reg.types_are_pointers {
            for index in 0..reg.types_count {
                let Some(slot) = reg
                    .types_rva
                    .checked_add(index.checked_mul(8).unwrap_or(u32::MAX))
                else {
                    continue;
                };
                let Ok(value) = pe.read_pointer_at_rva(slot) else {
                    continue;
                };
                if let Some(rva) = pe.pointer_to_rva(value) {
                    type_rva_map.insert(rva, index as i32);
                }
            }
        }
        let type_name_cache = vec![OnceCell::new(); reg.types_count as usize];
        Ok(RuntimeView {
            pe,
            reg,
            code,
            modules,
            module_issues,
            module_by_type,
            type_rva_map,
            type_name_cache,
        })
    }

    /// 直接从 DLL 文件构造（内部会读文件）。
    pub fn open_dll(
        path: impl AsRef<std::path::Path>,
        metadata: &Metadata,
    ) -> Result<(PeFile, MetadataRegistration)> {
        let pe = PeFile::open(path)?;
        let reg = find_metadata_registration(&pe, metadata)?;
        Ok((pe, reg))
    }

    /// 定位到的注册表。
    pub fn registration(&self) -> &MetadataRegistration {
        &self.reg
    }

    /// 定位到的代码注册表（找不到时为 `None`）。
    pub fn code_registration(&self) -> Option<&CodeRegistration> {
        self.code.as_ref()
    }

    /// 每个镜像的代码生成模块（找不到代码注册表时为空）。
    pub fn modules(&self) -> &[CodeGenModule] {
        &self.modules
    }

    pub fn module_issues(&self) -> &[ModuleIssue] {
        &self.module_issues
    }

    fn method_module_row(
        &self,
        metadata: &Metadata,
        method_index: usize,
    ) -> std::result::Result<(&CodeGenModule, u32), &'static str> {
        let method = metadata
            .methods()
            .get(method_index)
            .ok_or("invalid_method_index")?;
        let owner = usize::try_from(method.declaring_type).map_err(|_| "invalid_owner")?;
        let index = self
            .module_by_type
            .get(owner)
            .ok_or("invalid_owner")?
            .ok_or("module_missing")?;
        let module = &self.modules[index];
        let row = method.token & 0x00ff_ffff;
        if method.token >> 24 != 0x06 || row == 0 || row > module.method_pointer_count {
            return Err("invalid_method_token");
        }
        Ok((module, row))
    }

    /// 方法的本地代码 RVA（`methodPointers[row-1]`）。
    ///
    /// `method_index` 是 `Metadata::methods()` 里的全局下标；映射方式是按声明类型的
    /// 镜像序号选模块，再用方法 token 的低 24 位当模块内行号。
    pub fn method_pointer(&self, metadata: &Metadata, method_index: usize) -> Option<u32> {
        self.method_binding(metadata, method_index).ok()
    }

    pub fn method_binding(
        &self,
        metadata: &Metadata,
        method_index: usize,
    ) -> std::result::Result<u32, &'static str> {
        let (module, row) = self.method_module_row(metadata, method_index)?;
        if let Some(reason) = module.method_table_issue {
            return Err(reason);
        }
        let slot = (row - 1)
            .checked_mul(8)
            .and_then(|offset| module.method_pointers_rva.checked_add(offset))
            .ok_or("slot_overflow")?;
        let value = self
            .pe
            .read_pointer_at_rva(slot)
            .map_err(|_| "slot_unreadable")?;
        if value == 0 {
            return Err(crate::layout::empty_method_reason(metadata, method_index));
        }
        self.pe
            .pointer_to_rva(value)
            .filter(|&rva| {
                self.pe
                    .sections()
                    .iter()
                    .any(|s| s.is_executable() && s.contains_rva(rva))
            })
            .ok_or("invalid_code")
    }

    /// 方法对应的 invoker 函数 RVA（通过模块的 `invokerIndices` + 代码注册表）。
    pub fn invoker_pointer(&self, metadata: &Metadata, method_index: usize) -> Option<u32> {
        let code = self.code.as_ref()?;
        let (module, row) = self.method_module_row(metadata, method_index).ok()?;
        let invoker_index_rva = module
            .invoker_indices_rva?
            .checked_add((row - 1).checked_mul(4)?)?;
        let invoker_index = self.pe.read_i32_at_rva(invoker_index_rva).ok()?;
        if invoker_index < 0 || invoker_index as u32 >= code.invoker_pointers_count {
            return None;
        }
        let slot = code
            .invoker_pointers_rva
            .checked_add((invoker_index as u32).checked_mul(8)?)?;
        let value = self.pe.read_pointer_at_rva(slot).ok()?;
        self.pe.pointer_to_rva(value)
    }

    /// 指向压缩后的 PE 文件。
    pub fn pe(&self) -> &PeFile {
        self.pe
    }

    /// 第 `index` 个 `Il2CppType` 的 RVA。
    pub fn type_rva(&self, index: u32) -> Result<u32> {
        if index >= self.reg.types_count {
            return Err(Error::RvaOutOfRange {
                rva: self.reg.types_rva,
            });
        }
        if self.reg.types_are_pointers {
            let slot = self
                .reg
                .types_rva
                .checked_add(index.checked_mul(8).ok_or(Error::RvaOutOfRange {
                    rva: self.reg.types_rva,
                })?)
                .ok_or(Error::RvaOutOfRange {
                    rva: self.reg.types_rva,
                })?;
            let value = self.pe.read_pointer_at_rva(slot)?;
            self.pe
                .pointer_to_rva(value)
                .ok_or(Error::RvaOutOfRange { rva: slot })
        } else {
            index
                .checked_mul(IL2CPP_TYPE_SIZE as u32)
                .and_then(|n| self.reg.types_rva.checked_add(n))
                .ok_or(Error::RvaOutOfRange {
                    rva: self.reg.types_rva,
                })
        }
    }

    /// 读第 `index` 个 `Il2CppType`。
    pub fn read_type(&self, index: u32) -> Result<Il2CppType> {
        let rva = self.type_rva(index)?;
        rva.checked_add(11).ok_or(Error::RvaOutOfRange { rva })?;
        let data = self.pe.read_pointer_at_rva(rva)?;
        let attrs = self.pe.read_u32_at_rva(rva + 8)? as u16;
        let rest = self.pe.read_at_rva(rva + 10, 2)?;
        Ok(Il2CppType {
            rva,
            data,
            attrs,
            kind: rest[0],
            num_mods: rest[1],
        })
    }

    /// 字段偏移：类型定义下标 → 该类型第 `field_index` 个字段的字节偏移。
    ///
    /// `field_index` 是该类型字段数组里的序号（0 起，与 `fields_of` 对齐）。
    pub fn field_offset(&self, type_def_index: usize, field_index: usize) -> Option<i32> {
        let count = self.reg.field_offsets_count as usize;
        if type_def_index >= count {
            return None;
        }
        let slot_rva = self
            .reg
            .field_offsets_rva
            .checked_add(u32::try_from(type_def_index).ok()?.checked_mul(8)?)?;
        let array_va = self.pe.read_pointer_at_rva(slot_rva).ok()?;
        let array_rva = self.pe.pointer_to_rva(array_va)?;
        let offset_rva = array_rva.checked_add(u32::try_from(field_index).ok()?.checked_mul(4)?)?;
        self.pe.read_i32_at_rva(offset_rva).ok()
    }

    /// 类型的尺寸信息。
    pub fn type_sizes(&self, type_def_index: usize) -> Option<TypeDefinitionSizes> {
        let count = self.reg.type_definition_sizes_count as usize;
        if type_def_index >= count {
            return None;
        }
        let slot_rva = self
            .reg
            .type_definition_sizes_rva
            .checked_add(u32::try_from(type_def_index).ok()?.checked_mul(8)?)?;
        let struct_va = self.pe.read_pointer_at_rva(slot_rva).ok()?;
        let rva = self.pe.pointer_to_rva(struct_va)?;
        let bytes = self.pe.read_at_rva(rva, 16).ok()?;
        Some(TypeDefinitionSizes {
            instance_size: u32::from_le_bytes(bytes[0..4].try_into().ok()?),
            native_size: u32::from_le_bytes(bytes[4..8].try_into().ok()?),
            static_fields_size: i32::from_le_bytes(bytes[8..12].try_into().ok()?),
            thread_static_fields_size: i32::from_le_bytes(bytes[12..16].try_into().ok()?),
        })
    }

    pub fn type_name(&self, metadata: &Metadata, type_index: i32) -> String {
        self.resolved_name(metadata, type_index)
            .unwrap_or_else(|_| "<unresolved>".into())
    }

    /// 未解析的复合类型保留具体原因，不用占位文本填充缺失的泛型实参。
    pub fn resolved_name(&self, metadata: &Metadata, index: i32) -> NameResult {
        self.resolved_name_ref(metadata, index).map(str::to_owned)
    }

    /// 借用当前视图缓存的名字，批量查询和序列化时无需复制字符串。
    pub fn resolved_name_ref(
        &self,
        metadata: &Metadata,
        index: i32,
    ) -> std::result::Result<&str, &'static str> {
        let slot = usize::try_from(index).map_err(|_| "invalid_type_index")?;
        self.type_name_cache
            .get(slot)
            .ok_or("type_unreadable")?
            .get_or_init(|| self.type_name_inner(metadata, index, 0, &mut 4096))
            .as_deref()
            .map_err(|&reason| reason)
    }

    fn type_name_inner(
        &self,
        md: &Metadata,
        index: i32,
        depth: usize,
        budget: &mut usize,
    ) -> NameResult {
        *budget = budget.checked_sub(1).ok_or("type_complexity")?;
        if depth > 16 {
            return Err("type_depth");
        }
        let ty = self
            .read_type(u32::try_from(index).map_err(|_| "invalid_type_index")?)
            .map_err(|_| "type_unreadable")?;
        let mut nested = |ptr| {
            self.type_name_inner(
                md,
                self.type_index_from_pointer(ptr)
                    .ok_or("nested_type_missing")?,
                depth + 1,
                budget,
            )
        };
        let pointer = |rva: u32, offset: u32| {
            self.pe
                .read_pointer_at_rva(rva.checked_add(offset).ok_or("type_overflow")?)
                .map_err(|_| "type_unreadable")
        };
        let address = |ptr| self.pe.pointer_to_rva(ptr).ok_or("invalid_type_address");
        Ok(match ty.kind {
            type_kind::CLASS | type_kind::VALUETYPE => {
                let def = ty
                    .type_definition_index()
                    .and_then(|idx| md.types().get(idx))
                    .ok_or("definition_missing")?;
                let name = md.string(def.name_index).map_err(|_| "invalid_name")?;
                let namespace = md
                    .string(def.namespace_index)
                    .map_err(|_| "invalid_namespace")?;
                if namespace.is_empty() {
                    name.to_owned()
                } else {
                    let mut full = String::with_capacity(namespace.len() + 1 + name.len());
                    full.push_str(namespace);
                    full.push('.');
                    full.push_str(name);
                    full
                }
            }
            type_kind::VAR | type_kind::MVAR => {
                let param = md
                    .generic_parameters()
                    .get(ty.data as u32 as usize)
                    .ok_or("generic_parameter_missing")?;
                md.string(param.name_index)
                    .map_err(|_| "invalid_name")?
                    .to_owned()
            }
            type_kind::SZARRAY => format!("{}[]", nested(ty.data)?),
            type_kind::PTR => format!("{}*", nested(ty.data)?),
            type_kind::BYREF => format!("{}&", nested(ty.data)?),
            type_kind::ARRAY => {
                let array = address(ty.data)?;
                let rank = self
                    .pe
                    .read_at_rva(array.checked_add(8).ok_or("type_overflow")?, 1)
                    .map_err(|_| "array_rank")?[0];
                if !(1..=32).contains(&rank) {
                    return Err("array_rank");
                }
                let shape = if rank == 1 {
                    "*".to_owned()
                } else {
                    ",".repeat(rank as usize - 1)
                };
                format!("{}[{shape}]", nested(pointer(array, 0)?)?)
            }
            type_kind::GENERICINST => {
                let generic = address(ty.data)?;
                let base = nested(pointer(generic, 0)?)?;
                let instance = address(pointer(generic, 8)?)?;
                let argc = self
                    .pe
                    .read_u32_at_rva(instance)
                    .map_err(|_| "generic_arity")?;
                if !(1..=255).contains(&argc) {
                    return Err("generic_arity");
                }
                let argv = address(pointer(instance, 8)?)?;
                let mut name = base;
                name.push('<');
                for i in 0..argc {
                    if i > 0 {
                        name.push_str(", ");
                    }
                    name.push_str(&nested(pointer(argv, i * 8)?)?);
                }
                name.push('>');
                name
            }
            type_kind::FNPTR | type_kind::CMOD_REQD | type_kind::CMOD_OPT | type_kind::INTERNAL => {
                return Err("unsupported_type")
            }
            kind => type_kind::name(kind).ok_or("unknown_type")?.to_owned(),
        })
    }

    /// 反向解析：指针值（`ImageBase + RVA`）→ `types` 表下标。
    pub fn type_index_from_pointer(&self, value: u64) -> Option<i32> {
        let rva = self.pe.pointer_to_rva(value)?;
        self.type_index_at_rva(rva)
    }

    /// 反查某个 `Il2CppType` RVA 在 `types` 表里的下标。
    ///
    /// `types` 是指针数组时查构造时建好的 `type_rva_map`（O(1)），不再线性扫描。
    pub fn type_index_at_rva(&self, rva: u32) -> Option<i32> {
        if !self.reg.types_are_pointers {
            let base = self.reg.types_rva;
            if rva < base {
                return None;
            }
            let delta = rva - base;
            if delta % IL2CPP_TYPE_SIZE as u32 != 0 {
                return None;
            }
            return Some((delta / IL2CPP_TYPE_SIZE as u32) as i32);
        }
        self.type_rva_map.get(&rva).copied()
    }
}

/// 在 PE 里定位 `Il2CppMetadataRegistration`。
pub fn find_metadata_registration(
    pe: &PeFile,
    metadata: &Metadata,
) -> Result<MetadataRegistration> {
    let type_count = metadata.types().len() as u32;
    let min_types = metadata.max_type_index_plus_one() as u32;
    let data = pe.data();

    let mut scanned = 0usize;
    let mut reason = String::new();
    // 两个计数都在 8 字节对齐的结构内，偏移分别为 80 和 96。
    for (word_index, chunk) in data.chunks_exact(8).enumerate() {
        if chunk[..4] != type_count.to_le_bytes() {
            continue;
        }
        let offset = word_index * 8;
        scanned += 1;
        // 这个 u32 可能是 fieldOffsetsCount（结构 +80），也可能是
        // typeDefinitionsSizesCount（结构 +96）或其它无关数字。
        for count_offset in [80usize, 96] {
            let Some(start) = offset.checked_sub(count_offset) else {
                continue;
            };
            if start + METADATA_REGISTRATION_SIZE > data.len() {
                continue;
            }
            let Some(rva) = pe.file_offset_to_rva(start) else {
                continue;
            };
            match inspect_candidate(pe, rva, min_types, type_count) {
                Ok(reg) => return Ok(reg),
                Err(err) => {
                    if reason.is_empty() {
                        reason = err.to_string();
                    }
                }
            }
        }
    }
    Err(Error::MetadataRegistrationNotFound {
        scanned: scanned.max(1),
        expected: type_count,
    })
    .map_err(|err| {
        // 附上最后一个候选失败原因，方便排查偏移假设是否变化。
        if reason.is_empty() {
            err
        } else {
            Error::InvalidMetadataRegistration {
                offset: 0,
                reason: format!("{reason}（扫描 {scanned} 个计数候选）"),
            }
        }
    })
}

fn inspect_candidate(
    pe: &PeFile,
    rva: u32,
    min_types: u32,
    field_offsets_count: u32,
) -> Result<MetadataRegistration> {
    let read_u32 = |off: u32| -> Result<u32> { pe.read_u32_at_rva(rva + off) };
    let read_ptr = |off: u32| -> Result<u64> { pe.read_pointer_at_rva(rva + off) };
    let ptr_rva = |value: u64| -> Result<u32> {
        pe.pointer_to_rva(value)
            .ok_or(Error::InvalidMetadataRegistration {
                offset: rva as usize,
                reason: format!("指针 {value:#x} 不在镜像内"),
            })
    };

    let generic_classes_count = read_u32(0)?;
    let generic_insts_count = read_u32(16)?;
    let generic_method_table_count = read_u32(32)?;
    let types_count = read_u32(48)?;
    let method_specs_count = read_u32(64)?;
    let fld_count = read_u32(80)?;
    let sizes_count = read_u32(96)?;
    let metadata_usages_count = read_ptr(112)?;

    if fld_count != field_offsets_count || sizes_count != field_offsets_count {
        return Err(Error::InvalidMetadataRegistration {
            offset: rva as usize,
            reason: format!(
                "计数不匹配：fieldOffsets={fld_count} sizes={sizes_count} 期望 {field_offsets_count}"
            ),
        });
    }
    if types_count < min_types || types_count as usize > field_offsets_count as usize * 8 {
        return Err(Error::InvalidMetadataRegistration {
            offset: rva as usize,
            reason: format!("typesCount={types_count} 不在 [{min_types}, {field_offsets_count}*8]"),
        });
    }

    // 指针字段：计数为 0 时允许为 NULL，否则必须落在镜像内。
    let opt_ptr = |off: u32, count: u64| -> Result<Option<u32>> {
        let value = read_ptr(off)?;
        if value == 0 {
            if count == 0 {
                Ok(None)
            } else {
                Err(Error::InvalidMetadataRegistration {
                    offset: rva as usize,
                    reason: format!("+{off} 计数为 {count} 但指针为 NULL"),
                })
            }
        } else {
            ptr_rva(value).map(Some)
        }
    };

    let generic_classes_rva = opt_ptr(8, generic_classes_count as u64)?;
    let generic_insts_rva = opt_ptr(24, generic_insts_count as u64)?;
    let generic_method_table_rva = opt_ptr(40, generic_method_table_count as u64)?;
    let types_rva = ptr_rva(read_ptr(56)?)?;
    let method_specs_rva = opt_ptr(72, method_specs_count as u64)?;
    let field_offsets_rva = ptr_rva(read_ptr(88)?)?;
    let type_definition_sizes_rva = ptr_rva(read_ptr(104)?)?;
    let metadata_usages_rva = opt_ptr(120, metadata_usages_count)?;

    // types 数组：判定「指针数组」还是「内联结构」，并抽样验证 Il2CppType。
    let types_are_pointers = probe_types_are_pointers(pe, types_rva, types_count)?;
    validate_types_sample(pe, types_rva, types_count, types_are_pointers)?;

    // fieldOffsets：抽样验证偏移数组。
    validate_field_offsets_sample(pe, field_offsets_rva, field_offsets_count)?;

    // typeDefinitionsSizes：抽样验证 16 字节结构。
    validate_sizes_sample(pe, type_definition_sizes_rva, sizes_count)?;

    Ok(MetadataRegistration {
        file_offset: pe.rva_to_offset(rva).unwrap_or(0),
        rva,
        generic_classes_count,
        generic_classes_rva,
        generic_insts_count,
        generic_insts_rva,
        generic_method_table_count,
        generic_method_table_rva,
        types_count,
        types_rva,
        types_are_pointers,
        method_specs_count,
        method_specs_rva,
        field_offsets_count: fld_count,
        field_offsets_rva,
        type_definition_sizes_count: sizes_count,
        type_definition_sizes_rva,
        metadata_usages_count,
        metadata_usages_rva,
    })
}

fn probe_types_are_pointers(pe: &PeFile, types_rva: u32, count: u32) -> Result<bool> {
    let mut pointer_like = 0;
    let mut inline_like = 0;
    for index in sample_indices(count, 16) {
        let slot = types_rva + index * 8;
        if let Ok(value) = pe.read_pointer_at_rva(slot) {
            match pe.pointer_to_rva(value) {
                Some(target_rva) => {
                    if let Ok(bytes) = pe.read_at_rva(target_rva, 12) {
                        let kind = bytes[10];
                        if type_kind::name(kind).is_some() && bytes[8] < 0x02 {
                            pointer_like += 1;
                            continue;
                        }
                    }
                    pointer_like += 1;
                }
                None => inline_like += 1,
            }
        }
    }
    if pointer_like == 0 && inline_like > 0 {
        Ok(false)
    } else {
        Ok(true)
    }
}

fn validate_types_sample(pe: &PeFile, types_rva: u32, count: u32, pointers: bool) -> Result<()> {
    for index in sample_indices(count, 32) {
        let type_rva = if pointers {
            let slot = types_rva + index * 8;
            let value = pe.read_pointer_at_rva(slot)?;
            pe.pointer_to_rva(value)
                .ok_or(Error::InvalidMetadataRegistration {
                    offset: types_rva as usize,
                    reason: format!("types[{index}] 指针 {value:#x} 不在镜像内"),
                })?
        } else {
            types_rva + index * IL2CPP_TYPE_SIZE as u32
        };
        let bytes = pe.read_at_rva(type_rva, IL2CPP_TYPE_SIZE)?;
        let kind = bytes[10];
        let attrs = u16::from_le_bytes(bytes[8..10].try_into().expect("2 bytes"));
        if type_kind::name(kind).is_none() {
            return Err(Error::InvalidMetadataRegistration {
                offset: types_rva as usize,
                reason: format!("types[{index}] 的类型种类 {kind:#x} 非法"),
            });
        }
        if attrs > 0x7ff {
            return Err(Error::InvalidMetadataRegistration {
                offset: types_rva as usize,
                reason: format!("types[{index}] attrs={attrs:#x} 过大"),
            });
        }
    }
    Ok(())
}

fn validate_field_offsets_sample(pe: &PeFile, field_offsets_rva: u32, count: u32) -> Result<()> {
    for index in sample_indices(count, 32) {
        let slot = field_offsets_rva + index * 8;
        let value = pe.read_pointer_at_rva(slot)?;
        if value == 0 {
            // 零字段类型允许 NULL。
            continue;
        }
        let array_rva = pe
            .pointer_to_rva(value)
            .ok_or(Error::InvalidMetadataRegistration {
                offset: field_offsets_rva as usize,
                reason: format!("fieldOffsets[{index}] 指针 {value:#x} 不在镜像内"),
            })?;
        let offset = pe.read_i32_at_rva(array_rva)?;
        if offset != -1 && (offset as u32 & 0x7fff_ffff) > 0x10_0000 {
            return Err(Error::InvalidMetadataRegistration {
                offset: field_offsets_rva as usize,
                reason: format!("fieldOffsets[{index}][0] = {offset} 不合理"),
            });
        }
    }
    Ok(())
}

fn validate_sizes_sample(pe: &PeFile, sizes_rva: u32, count: u32) -> Result<()> {
    for index in sample_indices(count, 32) {
        let slot = sizes_rva + index * 8;
        let value = pe.read_pointer_at_rva(slot)?;
        let struct_rva = pe
            .pointer_to_rva(value)
            .ok_or(Error::InvalidMetadataRegistration {
                offset: sizes_rva as usize,
                reason: format!("typeDefinitionsSizes[{index}] 指针 {value:#x} 不在镜像内"),
            })?;
        let instance_size = pe.read_u32_at_rva(struct_rva)?;
        if instance_size > 0x0100_0000 {
            return Err(Error::InvalidMetadataRegistration {
                offset: sizes_rva as usize,
                reason: format!("typeDefinitionsSizes[{index}].instance_size={instance_size} 过大"),
            });
        }
    }
    Ok(())
}

fn sample_indices(count: u32, take: usize) -> Vec<u32> {
    if count == 0 {
        return Vec::new();
    }
    let mut indices: Vec<u32> = (0..count.min(take as u32)).collect();
    for extra in [count / 2, count.saturating_sub(1)] {
        if extra < count && !indices.contains(&extra) {
            indices.push(extra);
        }
    }
    indices
}

/// `Il2CppCodeRegistration`（x64：128 字节）。
#[derive(Debug, Clone, Serialize)]
pub struct CodeRegistration {
    pub rva: u32,
    pub file_offset: usize,
    pub reverse_pinvoke_wrapper_count: u32,
    pub generic_method_pointers_count: u32,
    pub invoker_pointers_count: u32,
    pub invoker_pointers_rva: u32,
    pub unresolved_virtual_call_count: u32,
    pub interop_data_count: u32,
    pub windows_runtime_factory_count: u32,
    pub code_gen_modules_count: u32,
    pub code_gen_modules_rva: u32,
}

/// 每个镜像的 `Il2CppCodeGenModule`（x64：136 字节）。
#[derive(Debug, Clone, Serialize)]
pub struct CodeGenModule {
    pub index: usize,
    /// 对应 `Metadata::images()` 里的下标（模块名匹配不上时为 `None`）。
    pub image_index: Option<usize>,
    /// 原始模块数组下标，排序和缺失项不影响它。
    pub slot: u32,
    pub rva: u32,
    pub file_offset: usize,
    pub name: String,
    pub method_pointer_count: u32,
    pub method_pointers_rva: u32,
    pub method_table_issue: Option<&'static str>,
    pub invoker_indices_rva: Option<u32>,
    pub metadata_registration_rva: Option<u32>,
    pub code_registration_rva: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct ModuleIssue {
    pub slot: u32,
    pub reason: &'static str,
}

struct ModuleScan {
    modules: Vec<CodeGenModule>,
    issues: Vec<ModuleIssue>,
}

const CODE_REGISTRATION_SIZE: usize = 128;
const MODULE_NAME_MAX: usize = 128;

/// 一次性发现代码注册表与全部代码生成模块；找不到时返回 `None`。
///
/// 布局依据 Unity 2022/2023（metadata 29，x64）。`Il2CppCodeRegistration` 是
/// 「计数 + 指针」交替的 128 字节结构，最后的 `codeGenModulesCount/codeGenModules`
/// 指向按镜像排列的 `Il2CppCodeGenModule`（136 字节）指针数组。
///
/// 定位策略：扫描 8 字节对齐位置，找「模块数等于镜像数、且模块指针数组里大半能
/// 按唯一名称匹配元数据镜像」的候选结构，并校验计数上界。
pub fn discover_code(
    pe: &PeFile,
    metadata: &Metadata,
    _reg: &MetadataRegistration,
) -> Option<(CodeRegistration, Vec<CodeGenModule>)> {
    scan_code(pe, metadata).map(|(code, scan)| (code, scan.modules))
}

fn scan_code(pe: &PeFile, metadata: &Metadata) -> Option<(CodeRegistration, ModuleScan)> {
    let image_names: Vec<String> = metadata
        .images()
        .iter()
        .map(|img| metadata.strings().get_lossy(img.name_index))
        .collect();
    let image_count = image_names.len() as u32;

    const COUNT_OFFSET: usize = 104;
    let last = pe.data().len().checked_sub(CODE_REGISTRATION_SIZE)?;
    let counts = &pe.data()[COUNT_OFFSET..last + COUNT_OFFSET + 8];
    for (word, chunk) in counts.chunks_exact(8).enumerate() {
        if chunk[..4] != image_count.to_le_bytes() {
            continue;
        }
        let offset = word * 8;
        let Some(code) = read_code_registration(pe, offset as u32, metadata) else {
            continue;
        };
        let Some(modules) = read_modules(pe, metadata, &code, &image_names) else {
            continue;
        };
        return Some((code, modules));
    }
    None
}

fn read_modules(
    pe: &PeFile,
    metadata: &Metadata,
    code: &CodeRegistration,
    image_names: &[String],
) -> Option<ModuleScan> {
    let mut modules = Vec::new();
    let mut issues = Vec::new();
    for slot in 0..code.code_gen_modules_count {
        match read_module(pe, metadata, code, slot) {
            Ok(module) => modules.push(module),
            Err(reason) => issues.push(ModuleIssue { slot, reason }),
        }
    }
    // 名称须双向唯一，错配会让整个镜像的方法指向别的模块。
    let mut counts = HashMap::new();
    for module in &modules {
        *counts.entry(module.name.clone()).or_insert(0usize) += 1;
    }
    for module in &mut modules {
        let mut matches = image_names
            .iter()
            .enumerate()
            .filter(|(_, name)| **name == module.name);
        let first = matches.next();
        if counts[&module.name] != 1 || matches.next().is_some() {
            issues.push(ModuleIssue {
                slot: module.slot,
                reason: "ambiguous_name",
            });
        } else if let Some((index, _)) = first {
            module.image_index = Some(index);
            if let Some(reason) = module.method_table_issue {
                issues.push(ModuleIssue {
                    slot: module.slot,
                    reason,
                });
            }
        } else {
            issues.push(ModuleIssue {
                slot: module.slot,
                reason: "image_missing",
            });
        }
    }
    if modules.iter().filter(|m| m.image_index.is_some()).count() * 2 < image_names.len() {
        return None;
    }
    modules.sort_by_key(|m| m.image_index.unwrap_or(usize::MAX));
    for (index, module) in modules.iter_mut().enumerate() {
        module.index = index;
    }
    issues.sort_by_key(|issue| issue.slot);
    Some(ModuleScan { modules, issues })
}

fn read_module(
    pe: &PeFile,
    metadata: &Metadata,
    code: &CodeRegistration,
    slot: u32,
) -> std::result::Result<CodeGenModule, &'static str> {
    let entry = slot
        .checked_mul(8)
        .and_then(|n| code.code_gen_modules_rva.checked_add(n))
        .ok_or("slot_overflow")?;
    let value = pe
        .read_pointer_at_rva(entry)
        .map_err(|_| "slot_unreadable")?;
    if value == 0 {
        return Err("empty_slot");
    }
    let rva = pe.pointer_to_rva(value).ok_or("module_outside_image")?;
    let file_offset = pe.rva_to_offset(rva).ok_or("module_unmapped")?;
    rva.checked_add(135).ok_or("module_overflow")?;
    let name_va = pe
        .read_pointer_at_rva(rva)
        .map_err(|_| "header_unreadable")?;
    let name_rva = pe.pointer_to_rva(name_va).ok_or("invalid_name_address")?;
    let name = pe
        .read_c_string_at_rva(name_rva, MODULE_NAME_MAX)
        .map_err(|_| "name_unreadable")?;
    // 编译器生成的镜像可能没有扩展名，须能在元数据中按原名核实。
    if name.is_empty()
        || !(name.ends_with(".dll")
            || name.ends_with(".exe")
            || metadata
                .images()
                .iter()
                .any(|img| metadata.string(img.name_index).ok() == Some(name.as_str())))
    {
        return Err("invalid_name");
    }
    let method_pointer_count = pe
        .read_u32_at_rva(rva + 8)
        .map_err(|_| "header_unreadable")?;
    if method_pointer_count as usize > metadata.methods().len() {
        return Err("invalid_method_count");
    }
    let method_pointers_rva = if method_pointer_count == 0 {
        0
    } else {
        let va = pe
            .read_pointer_at_rva(rva + 16)
            .map_err(|_| "header_unreadable")?;
        pe.pointer_to_rva(va).ok_or("method_table_unmapped")?
    };
    let invoker_indices_rva = ptr_rva(pe, rva + 40);
    let metadata_registration_rva = ptr_rva(pe, rva + 120);
    let code_registration_rva = ptr_rva(pe, rva + 128);

    // 抽样验证方法指针落在可执行区段。数组前部可能有成片的 0（被裁剪/由运行时
    // 填的方法），所以不能只看开头，按四分之一位置分散抽样。
    // 映射到零填充区的表在磁盘上没有数据，不能据此否定已经核实的镜像名。
    let method_table_issue = (method_pointer_count > 0
        && pe.rva_to_offset(method_pointers_rva).is_none())
    .then_some("method_table_not_file_backed");
    if method_pointer_count > 0 && method_table_issue.is_none() {
        let count = method_pointer_count as usize;
        let mut samples: Vec<_> = (0..count.min(4)).collect();
        for frac in [1usize, 2, 3] {
            samples.push(count * frac / 4);
        }
        if count > 4 {
            samples.extend([count - 1, count - 2, count - 3, count - 4]);
        }
        samples.sort_unstable();
        samples.dedup();
        let mut checked = 0;
        for index in samples {
            let address = (index as u32)
                .checked_mul(8)
                .and_then(|n| method_pointers_rva.checked_add(n))
                .ok_or("method_table_overflow")?;
            let value = pe
                .read_pointer_at_rva(address)
                .map_err(|_| "method_table_unreadable")?;
            if value == 0 {
                continue;
            }
            let fn_rva = pe.pointer_to_rva(value).ok_or("invalid_method_address")?;
            if !pe
                .sections()
                .iter()
                .any(|s| s.is_executable() && s.contains_rva(fn_rva))
            {
                return Err("non_executable_method");
            }
            checked += 1;
        }
        if checked == 0 && method_pointer_count > 4096 {
            return Err("no_sample_body");
        }
    }

    Ok(CodeGenModule {
        index: 0,
        slot,
        image_index: None,
        rva,
        file_offset,
        name,
        method_pointer_count,
        method_pointers_rva,
        method_table_issue,
        invoker_indices_rva,
        metadata_registration_rva,
        code_registration_rva,
    })
}

fn ptr_rva(pe: &PeFile, offset: u32) -> Option<u32> {
    let va = pe.read_pointer_at_rva(offset).ok()?;
    if va == 0 {
        None
    } else {
        pe.pointer_to_rva(va)
    }
}

fn read_code_registration(
    pe: &PeFile,
    file_offset: u32,
    metadata: &Metadata,
) -> Option<CodeRegistration> {
    let rva = pe.file_offset_to_rva(file_offset as usize)?;
    if pe.read_at_rva(rva, CODE_REGISTRATION_SIZE).is_err() {
        return None;
    }
    let max_count = metadata.methods().len() as u32 + 1;
    let reverse_pinvoke_wrapper_count = pe.read_u32_at_rva(rva).ok()?;
    let generic_method_pointers_count = pe.read_u32_at_rva(rva + 16).ok()?;
    let invoker_pointers_count = pe.read_u32_at_rva(rva + 40).ok()?;
    let invoker_pointers_rva = ptr_rva(pe, rva + 48);
    let unresolved_virtual_call_count = pe.read_u32_at_rva(rva + 56).ok()?;
    let interop_data_count = pe.read_u32_at_rva(rva + 72).ok()?;
    let windows_runtime_factory_count = pe.read_u32_at_rva(rva + 88).ok()?;
    let code_gen_modules_count = pe.read_u32_at_rva(rva + 104).ok()?;
    let code_gen_modules_rva = ptr_rva(pe, rva + 112)?;
    if reverse_pinvoke_wrapper_count > max_count
        || generic_method_pointers_count > max_count
        || invoker_pointers_count > max_count
        || unresolved_virtual_call_count > max_count
        || interop_data_count > max_count
        || windows_runtime_factory_count > max_count
        || code_gen_modules_count == 0
        || code_gen_modules_count > metadata.images().len() as u32 * 2
    {
        return None;
    }
    if invoker_pointers_count > 0 && invoker_pointers_rva.is_none() {
        return None;
    }

    Some(CodeRegistration {
        rva,
        file_offset: file_offset as usize,
        reverse_pinvoke_wrapper_count,
        generic_method_pointers_count,
        invoker_pointers_count,
        invoker_pointers_rva: invoker_pointers_rva.unwrap_or(0),
        unresolved_virtual_call_count,
        interop_data_count,
        windows_runtime_factory_count,
        code_gen_modules_count,
        code_gen_modules_rva,
    })
}

/// 定位代码注册表（不返回模块列表）。
pub fn find_code_registration(
    pe: &PeFile,
    metadata: &Metadata,
    reg: &MetadataRegistration,
) -> Result<CodeRegistration> {
    match discover_code(pe, metadata, reg) {
        Some((code, _)) => Ok(code),
        None => Err(Error::InvalidMetadataRegistration {
            offset: reg.rva as usize,
            reason: "找不到 Il2CppCodeRegistration（模块扫描失败）".to_string(),
        }),
    }
}
