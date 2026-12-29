//! * 对 `IL2CPP_TYPE_CLASS` / `IL2CPP_TYPE_VALUETYPE`，`Il2CppType.data` 在
//!   磁盘上是 **typeDefinitionIndex**（不是类指针）；
//! * `fieldOffsets[typeIndex]` 指向该类型字段偏移数组，按字段声明顺序；
//! * `typeDefinitionsSizes[typeIndex]` 指向
//!   `{ instance_size, native_size, static_fields_size, thread_static_fields_size }`。

mod modules;
mod names;
mod registration;

use modules::scan_code;
pub use modules::{discover_code, find_code_registration};
pub use registration::find_metadata_registration;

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

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Il2CppType {
    /// 指向 `Il2CppType` 的 RVA。
    pub rva: u32,
    /// union 的原始 8 字节（类索引 / 指针 / 泛型参数下标）。
    pub data: u64,
    /// `TypeAttributes` 标志。
    pub attrs: u16,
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

#[derive(Debug, Clone, Serialize)]
pub struct MetadataRegistration {
    pub file_offset: usize,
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

    pub fn open_dll(
        path: impl AsRef<std::path::Path>,
        metadata: &Metadata,
    ) -> Result<(PeFile, MetadataRegistration)> {
        let pe = PeFile::open(path)?;
        let reg = find_metadata_registration(&pe, metadata)?;
        Ok((pe, reg))
    }

    pub fn registration(&self) -> &MetadataRegistration {
        &self.reg
    }

    pub fn code_registration(&self) -> Option<&CodeRegistration> {
        self.code.as_ref()
    }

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

    pub fn pe(&self) -> &PeFile {
        self.pe
    }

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
