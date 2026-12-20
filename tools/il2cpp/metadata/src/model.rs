//! 模型保留文件中的原始下标，成员区间和名称由 Metadata 解析。

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Image {
    pub name_index: u32,
    pub assembly_index: i32,
    pub type_start: i32,
    pub type_count: u32,
    pub exported_type_start: i32,
    pub exported_type_count: u32,
    /// 入口方法下标，`-1` 表示没有。
    pub entry_point_index: i32,
    pub token: u32,
    pub custom_attribute_start: i32,
    pub custom_attribute_count: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssemblyName {
    pub name_index: u32,
    pub culture_index: u32,
    pub public_key_index: u32,
    pub hash_alg: u32,
    pub hash_len: i32,
    pub flags: u32,
    pub major: i32,
    pub minor: i32,
    pub build: i32,
    pub revision: i32,
    /// 公钥 token（8 字节）。
    pub public_key_token: [u8; 8],
}

#[derive(Debug, Clone, Serialize)]
pub struct Assembly {
    pub image_index: i32,
    pub token: u32,
    pub referenced_assembly_start: i32,
    pub referenced_assembly_count: i32,
    pub name: AssemblyName,
}

#[derive(Debug, Clone, Serialize)]
pub struct TypeDef {
    pub name_index: u32,
    pub namespace_index: u32,
    /// 该类型的 `Il2CppType` 下标（byval）。
    pub byval_type_index: i32,
    /// 声明该类型的 `Il2CppType` 下标（嵌套类型用，否则 -1）。
    pub declaring_type_index: i32,
    /// 父类 `Il2CppType` 下标。
    pub parent_type_index: i32,
    /// 元素类型的 `Il2CppType` 下标（枚举/数组等用）。
    pub element_type_index: i32,
    /// 泛型容器下标，`-1` 表示非泛型。
    pub generic_container_index: i32,
    /// `TypeAttributes` 标志。
    pub flags: u32,
    pub field_start: i32,
    pub method_start: i32,
    pub event_start: i32,
    pub property_start: i32,
    pub nested_types_start: i32,
    pub interfaces_start: i32,
    pub vtable_start: i32,
    pub interface_offsets_start: i32,
    /// 本地 v29 扩展布局的附加字，标准布局为 0。
    pub reserved: u32,
    pub method_count: u16,
    pub property_count: u16,
    pub field_count: u16,
    pub event_count: u16,
    pub nested_type_count: u16,
    pub vtable_count: u16,
    pub interfaces_count: u16,
    pub interface_offsets_count: u16,
    /// 位域：bit0 = valuetype，bit1 = enum，bit2 = has_finalize，bit3 = has_cctor，
    /// bit4 = is_blittable，bit5 = is_import_or_windows_runtime，其余为 packing/size 信息。
    pub bitfield: u32,
    pub token: u32,
}

impl TypeDef {
    pub fn is_value_type(&self) -> bool {
        self.bitfield & 0x1 != 0
    }

    pub fn is_enum(&self) -> bool {
        self.bitfield & 0x2 != 0
    }

    pub fn is_interface(&self) -> bool {
        self.flags & 0x20 != 0
    }

    pub fn is_abstract(&self) -> bool {
        self.flags & 0x80 != 0
    }

    pub fn is_sealed(&self) -> bool {
        self.flags & 0x100 != 0
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MethodDef {
    pub name_index: u32,
    pub declaring_type: i32,
    /// 返回值的 `Il2CppType` 下标。
    pub return_type: i32,
    /// v31 将返回参数的标识放在返回类型与参数起点之间。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_parameter_token: Option<u32>,
    pub parameter_start: i32,
    /// 泛型容器下标，`-1` 表示非泛型。
    pub generic_container: i32,
    pub token: u32,
    /// `MethodAttributes`。
    pub flags: u16,
    /// `MethodImplAttributes`。
    pub iflags: u16,
    /// vtable 槽位。
    pub slot: u16,
    pub parameter_count: u16,
}

#[derive(Debug, Clone, Serialize)]
pub struct FieldDef {
    pub name_index: u32,
    /// 字段类型的 `Il2CppType` 下标。
    pub type_index: i32,
    pub token: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParameterDef {
    pub name_index: u32,
    pub token: u32,
    /// 参数类型的 `Il2CppType` 下标。
    pub type_index: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PropertyDef {
    pub name_index: u32,
    /// getter 方法下标，`-1` 表示没有。
    pub get: i32,
    /// setter 方法下标，`-1` 表示没有。
    pub set: i32,
    pub attrs: u32,
    pub token: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventDef {
    pub name_index: u32,
    /// 事件类型的 `Il2CppType` 下标。
    pub type_index: i32,
    pub add: i32,
    pub remove: i32,
    pub raise: i32,
    pub token: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct GenericContainer {
    /// 所属类型或方法的下标。
    pub owner_index: i32,
    pub type_argc: i32,
    /// 1 = 方法的泛型容器，0 = 类型的泛型容器。
    pub is_method: i32,
    pub generic_parameter_start: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct GenericParameter {
    /// 所属类型或方法的下标。
    pub owner_index: i32,
    pub name_index: u32,
    pub constraints_start: i16,
    pub constraints_count: i16,
    pub num: u16,
    pub flags: u16,
}
