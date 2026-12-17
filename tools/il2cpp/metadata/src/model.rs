//! 元数据里各个区段的记录模型。
//!
//! 字段名与 Unity 的 `Il2Cpp*Definition` 保持一致；所有 `*_index` / `*_start`
//! 都是**原始下标**，不带语义校验。语义解释（类型全名、成员区间、字段/方法边界）
//! 由 [`crate::Metadata`] 提供。
//!
//! 每个结构都标注了在当前支持版本（29）下的字节数；这些大小经过真实
//! `global-metadata.dat` 的区段长度与记录数交叉校验（见
//! `Metadata::open` 的完整性检查与 `tests/real_metadata.rs`）。

use serde::Serialize;

/// 镜像（`Il2CppImageDefinition`），版本 29 下 40 字节。
#[derive(Debug, Clone, Serialize)]
pub struct Image {
    /// 镜像名（如 `Assembly-CSharp.dll`）的字符串下标。
    pub name_index: u32,
    /// 所属程序集下标。
    pub assembly_index: i32,
    /// 该镜像第一个类型定义的全局下标。
    pub type_start: i32,
    /// 类型定义数量。
    pub type_count: u32,
    /// 导出类型起始下标（版本 29 保留）。
    pub exported_type_start: i32,
    /// 导出类型数量。
    pub exported_type_count: u32,
    /// 入口方法下标，`-1` 表示没有。
    pub entry_point_index: i32,
    /// 元数据 token。
    pub token: u32,
    /// 自定义属性区间起始下标。
    pub custom_attribute_start: i32,
    /// 自定义属性区间数量。
    pub custom_attribute_count: u32,
}

/// 程序集名（`Il2CppAssemblyNameDefinition`）。
#[derive(Debug, Clone, Serialize)]
pub struct AssemblyName {
    /// 名字字符串下标。
    pub name_index: u32,
    /// culture 字符串下标。
    pub culture_index: u32,
    /// 公钥字符串下标。
    pub public_key_index: u32,
    /// 哈希算法。
    pub hash_alg: u32,
    /// 哈希长度。
    pub hash_len: i32,
    /// 程序集标志。
    pub flags: u32,
    pub major: i32,
    pub minor: i32,
    pub build: i32,
    pub revision: i32,
    /// 公钥 token（8 字节）。
    pub public_key_token: [u8; 8],
}

/// 程序集（`Il2CppAssemblyDefinition`），版本 29 下 64 字节。
#[derive(Debug, Clone, Serialize)]
pub struct Assembly {
    /// 对应镜像下标。
    pub image_index: i32,
    /// 元数据 token。
    pub token: u32,
    /// 引用程序集区间起始下标。
    pub referenced_assembly_start: i32,
    /// 引用程序集数量。
    pub referenced_assembly_count: i32,
    /// 程序集名。
    pub name: AssemblyName,
}

/// 类型定义（`Il2CppTypeDefinition`），版本 29 下 **92 字节**。
///
/// 布局（实测校验）：
///
/// ```text
/// +0  name_index            u32     +56 vtable_start             i32
/// +4  namespace_index       u32     +60 interface_offsets_start  i32
/// +8  byval_type_index      i32     +64 reserved                 u32
/// +12 declaring_type_index  i32     +68 method_count             u16
/// +16 parent_type_index     i32     +70 property_count           u16
/// +20 element_type_index    i32     +72 field_count              u16
/// +24 generic_container_ix  i32     +74 event_count              u16
/// +28 flags                 u32     +76 nested_type_count        u16
/// +32 field_start           i32     +78 vtable_count             u16
/// +36 method_start          i32     +80 interfaces_count         u16
/// +40 event_start           i32     +82 interface_offsets_count  u16
/// +44 property_start        i32     +84 bitfield                 u32
/// +48 nested_types_start    i32     +88 token                    u32
/// +52 interfaces_start      i32
/// ```
#[derive(Debug, Clone, Serialize)]
pub struct TypeDef {
    /// 类型名。
    pub name_index: u32,
    /// 命名空间。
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
    /// 字段定义起始下标。
    pub field_start: i32,
    /// 方法定义起始下标。
    pub method_start: i32,
    /// 事件定义起始下标。
    pub event_start: i32,
    /// 属性定义起始下标。
    pub property_start: i32,
    /// 嵌套类型下标列表起始位置。
    pub nested_types_start: i32,
    /// 接口列表起始位置。
    pub interfaces_start: i32,
    /// vtable 方法起始位置。
    pub vtable_start: i32,
    /// 接口偏移对起始位置。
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
    /// 元数据 token（`0x02xxxxxx`）。
    pub token: u32,
}

impl TypeDef {
    /// 是否是值类型。
    pub fn is_value_type(&self) -> bool {
        self.bitfield & 0x1 != 0
    }

    /// 是否是枚举。
    pub fn is_enum(&self) -> bool {
        self.bitfield & 0x2 != 0
    }

    /// 是否是接口（`TypeAttributes.Interface = 0x20`）。
    pub fn is_interface(&self) -> bool {
        self.flags & 0x20 != 0
    }

    /// 是否是抽象类（`TypeAttributes.Abstract = 0x80`）。
    pub fn is_abstract(&self) -> bool {
        self.flags & 0x80 != 0
    }

    /// 是否是密封类（`TypeAttributes.Sealed = 0x100`）。
    pub fn is_sealed(&self) -> bool {
        self.flags & 0x100 != 0
    }
}

/// 方法定义（`Il2CppMethodDefinition`），版本 29 下 32 字节。
#[derive(Debug, Clone, Serialize)]
pub struct MethodDef {
    /// 方法名。
    pub name_index: u32,
    /// 声明类型的类型定义下标。
    pub declaring_type: i32,
    /// 返回值的 `Il2CppType` 下标。
    pub return_type: i32,
    /// v31 将返回参数的标识放在返回类型与参数起点之间。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_parameter_token: Option<u32>,
    /// 参数区间起始下标。
    pub parameter_start: i32,
    /// 泛型容器下标，`-1` 表示非泛型。
    pub generic_container: i32,
    /// 元数据 token。
    pub token: u32,
    /// `MethodAttributes`。
    pub flags: u16,
    /// `MethodImplAttributes`。
    pub iflags: u16,
    /// vtable 槽位。
    pub slot: u16,
    /// 参数个数。
    pub parameter_count: u16,
}

/// 字段定义（`Il2CppFieldDefinition`），版本 29 下 12 字节。
#[derive(Debug, Clone, Serialize)]
pub struct FieldDef {
    /// 字段名。
    pub name_index: u32,
    /// 字段类型的 `Il2CppType` 下标。
    pub type_index: i32,
    /// 元数据 token。
    pub token: u32,
}

/// 参数定义（`Il2CppParameterDefinition`），版本 29 下 12 字节。
#[derive(Debug, Clone, Serialize)]
pub struct ParameterDef {
    /// 参数名。
    pub name_index: u32,
    /// 元数据 token。
    pub token: u32,
    /// 参数类型的 `Il2CppType` 下标。
    pub type_index: i32,
}

/// 属性定义（`Il2CppPropertyDefinition`），版本 29 下 20 字节。
#[derive(Debug, Clone, Serialize)]
pub struct PropertyDef {
    /// 属性名。
    pub name_index: u32,
    /// getter 方法下标，`-1` 表示没有。
    pub get: i32,
    /// setter 方法下标，`-1` 表示没有。
    pub set: i32,
    /// 属性标志。
    pub attrs: u32,
    /// 元数据 token。
    pub token: u32,
}

/// 事件定义（`Il2CppEventDefinition`），版本 29 下 24 字节。
#[derive(Debug, Clone, Serialize)]
pub struct EventDef {
    /// 事件名。
    pub name_index: u32,
    /// 事件类型的 `Il2CppType` 下标。
    pub type_index: i32,
    /// add 方法下标。
    pub add: i32,
    /// remove 方法下标。
    pub remove: i32,
    /// raise 方法下标。
    pub raise: i32,
    /// 元数据 token。
    pub token: u32,
}

/// 泛型容器（`Il2CppGenericContainer`），16 字节。
#[derive(Debug, Clone, Serialize)]
pub struct GenericContainer {
    /// 所属类型或方法的下标。
    pub owner_index: i32,
    /// 泛型参数个数。
    pub type_argc: i32,
    /// 1 = 方法的泛型容器，0 = 类型的泛型容器。
    pub is_method: i32,
    /// 第一个泛型参数的下标。
    pub generic_parameter_start: i32,
}

/// 泛型参数（`Il2CppGenericParameter`），16 字节。
#[derive(Debug, Clone, Serialize)]
pub struct GenericParameter {
    /// 所属类型或方法的下标。
    pub owner_index: i32,
    /// 参数名。
    pub name_index: u32,
    /// 约束列表起始下标。
    pub constraints_start: i16,
    /// 约束数量。
    pub constraints_count: i16,
    /// 参数序号。
    pub num: u16,
    /// 标志。
    pub flags: u16,
}
