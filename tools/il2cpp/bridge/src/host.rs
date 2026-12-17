//! `Host` 抽象：把「读写 IL2CPP 运行时」压缩成桥需要的几个操作。
//!
//! 真实实现是 `runtime::RuntimeHost`（Windows GameAssembly / Android libil2cpp 的 C API）；
//! 测试实现是内存里的假主机。所有指针都用 `u64` 传（跨 JSON、跨进程安全），
//! 不得在 JSON 里暴露 Rust 指针语义。

use anyhow::Result;

/// 宿主信息。
#[derive(Debug, Clone, serde::Serialize)]
pub struct HostInfo {
    /// `GameAssembly.dll` 的加载基址。
    pub game_assembly_base: u64,
    /// 解析到的 il2cpp C API 个数。
    pub api_count: usize,
    /// IL2CPP 当前域是否已挂接（`il2cpp_domain_get` 非空）。
    pub domain_ready: bool,
    /// 运行时描述（实现自报，便于排查）。
    pub detail: String,
}

/// 字段的底层类型分类（决定读几个字节、怎么解码）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeKind {
    Boolean,
    I1,
    U1,
    I2,
    U2,
    I4,
    U4,
    I8,
    U8,
    R4,
    R8,
    Pointer,
    String,
    Object,
    Array,
    ValueType,
    Generic,
    Unknown,
}

impl TypeKind {
    /// 读/写该类型需要的字节数；`None` = 大小由运行时决定（值类型/泛型）。
    pub fn size(self) -> Option<usize> {
        Some(match self {
            TypeKind::Boolean | TypeKind::I1 | TypeKind::U1 => 1,
            TypeKind::I2 | TypeKind::U2 => 2,
            TypeKind::I4 | TypeKind::U4 | TypeKind::R4 => 4,
            TypeKind::I8 | TypeKind::U8 | TypeKind::R8 => 8,
            TypeKind::Pointer | TypeKind::String | TypeKind::Object | TypeKind::Array => 8,
            TypeKind::ValueType | TypeKind::Generic | TypeKind::Unknown => return None,
        })
    }

    /// 是否是引用类型（字段里存的是对象指针）。
    pub fn is_reference(self) -> bool {
        matches!(self, TypeKind::String | TypeKind::Object | TypeKind::Array)
    }
}

/// 一个字段。
#[derive(Debug, Clone, serde::Serialize)]
pub struct FieldInfo {
    pub name: String,
    /// 实例字段是对象内偏移；静态字段是静态区偏移（仍可用来定位，读写走 static API）。
    pub offset: i32,
    pub is_static: bool,
    pub kind: TypeKind,
    /// 类型名（`System.Int32`、`Torappu.PlayerDataModel` 这种）。
    pub type_name: String,
}

/// 一次字段读取的结果。
#[derive(Debug, Clone, serde::Serialize)]
pub struct FieldValue {
    /// 原始字节（大端无关，按小端存储；`hex` 由协议层转换）。
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub kind: TypeKind,
    /// 标量解码值或 `System.String` 的文本；无法解码时为 `None`。
    pub text: Option<String>,
    /// 引用类型字段指向的对象地址（`System.String` 时即字符串对象）。
    pub object: Option<u64>,
}

/// 一个方法。
#[derive(Debug, Clone, serde::Serialize)]
pub struct MethodInfo {
    pub name: String,
    pub param_count: u32,
    pub pointer: u64,
    pub is_static: bool,
}

/// 调用参数（由协议层解析后交给宿主）。
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Null,
    Bool(bool),
    I4(i32),
    I8(i64),
    U8(u64),
    R4(f32),
    R8(f64),
    Str(String),
    /// 已经是 IL2CPP 对象/结构指针。
    Ptr(u64),
}

/// 方法调用结果。
#[derive(Debug, Clone, serde::Serialize)]
pub struct InvokeResult {
    /// 返回对象指针（void 或有异常时为 `None`）。
    pub object: Option<u64>,
    /// `System.String` 返回值直接解码成文本。
    pub text: Option<String>,
    /// 托管异常。非空表示调用抛了异常。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exception: Option<String>,
}

/// 桥依赖的宿主能力。
///
/// 所有指针是目标进程内的地址（`u64`）。实现方负责 `il2cpp_thread_attach`
/// 之类的线程挂接（真实宿主在操作前调用一次）。
pub trait Host: Send + Sync {
    /// 宿主信息。
    fn info(&self) -> HostInfo;

    /// 按程序集名（可选）/命名空间/类型名查类，返回类指针。
    fn find_class(&self, image: Option<&str>, namespace: &str, name: &str) -> Result<Option<u64>>;

    /// 枚举类的字段。
    fn list_fields(&self, class: u64) -> Result<Vec<FieldInfo>>;

    /// 字段指针（按名字精确查找）。
    fn find_field(&self, class: u64, name: &str) -> Result<Option<(u64, FieldInfo)>>;

    /// 读字段：`object` 为 `None` 时读静态字段。
    fn read_field(
        &self,
        class: u64,
        field: &str,
        object: Option<u64>,
    ) -> Result<Option<FieldValue>>;

    /// 写字段：`object` 为 `None` 时写静态字段；返回写入字节数。
    fn write_field(
        &self,
        class: u64,
        field: &str,
        object: Option<u64>,
        bytes: &[u8],
    ) -> Result<Option<usize>>;

    /// 按名字和参数个数找方法。
    fn find_method(&self, class: u64, name: &str, argc: i32) -> Result<Option<MethodInfo>>;

    /// 调方法：`object` 为 `None` 时调静态方法。
    fn invoke(
        &self,
        class: u64,
        method: &str,
        argc: i32,
        object: Option<u64>,
        args: &[Arg],
    ) -> Result<Option<InvokeResult>>;

    /// 读 `System.String` 的文本。
    fn read_string(&self, object: u64) -> Result<String>;

    /// 分配一个类的新对象（`il2cpp_object_new`）。返回对象指针。
    fn new_object(&self, class: u64) -> Result<u64>;

    /// 新建一个 `System.String`（`il2cpp_string_new`）。返回字符串对象指针。
    fn new_string(&self, text: &str) -> Result<u64>;

    /// 把返回引用类型的方法入口替换成「返回固定字符串」的桩。
    ///
    /// `argc` 用来定位方法；仅替换返回值的模式支持任意参数个数（参数被桩忽略，
    /// 由调用方按 ABI 清理）。`call_original = true` 时先搬移方法入口指令、建跳板，
    /// 桩里先调用原方法；原方法返回非空对象时原样返回，否则返回固定文本。
    /// 该模式目前只支持 0 参数方法。若入口指令无法搬移则报错。
    ///
    /// 返回被 hook 的代码地址；宿主不支持时返回 `Ok(None)`。
    fn hook_method(
        &self,
        _class: u64,
        _method: &str,
        _argc: i32,
        _text: &str,
        _call_original: bool,
    ) -> Result<Option<u64>> {
        Ok(None)
    }

    /// 恢复被 [`Host::hook_method`] 覆盖的原始代码。返回是否真的恢复了一段。
    fn unhook_method(&self, _class: u64, _method: &str, _argc: i32) -> Result<bool> {
        Ok(false)
    }

    /// 是否静态字段（辅助：某些宿主需要先知道）。
    fn field_is_static(&self, class: u64, field: &str) -> Result<Option<bool>> {
        Ok(self
            .find_field(class, field)?
            .map(|(_, info)| info.is_static))
    }
}
