//! 平台无关的 IL2CPP 元数据核心。
//!
//! 读取 Unity IL2CPP 的 `global-metadata.dat`，把其中的字符串池、镜像、程序集、
//! 类型定义、方法定义、字段定义等还原成可查询的模型。目标是为后续
//! 「进程内读写游戏数据 / 调函数」的运行时桥提供**离线可验证**的类型与方法表：
//! 先在这里把名字、token、成员区间算对，再由运行时桥把「类型索引 / 方法索引」
//! 绑定到真实的 `Il2CppClass*` 与函数指针。
//!
//! # 当前支持
//!
//! * 元数据版本 **29**（Unity 2021.2–2022.3 一系；本仓对应的明日方舟 PC 客户端实测为 29）。
//! * 字符串池、string literal、镜像、程序集（含 assembly name）、类型定义、
//!   方法定义、字段定义、参数定义、属性定义、事件定义、泛型容器/泛型参数。
//! * 名字解析：类型全名（`Namespace.Name`）、按名字/子串查类型、查方法、查字段。
//! * 二进制绑定（`pe` / `registry`）：PE32/PE32+ 解析、`Il2CppMetadataRegistration`
//!   与 `Il2CppCodeRegistration` 定位、字段偏移、`Il2CppType` 类型名、方法 RVA。
//! * 外部进程读写（`memory`，Windows）：`OpenProcess` + `Read/WriteProcessMemory`，
//!   按「模块基址 + RVA」或「对象地址 + 字段偏移」直接读写目标进程内存。
//!
//! # 已知边界
//!
//! * 只支持 metadata 29 + 本客户端的 x64 布局；其它版本会报错而不是猜。
//! * 版本 29 的 `Il2CppTypeDefinition` 有 4 字节用途未知（偏移 64），实测不影响
//!   解析（见 `model::TypeDef::reserved`），保留原样以便将来对齐。
//! * `memory` 是进程外访问，不注入、不 hook；`runtime_invoke`（远程调用）与
//!   `hook_method` 还没实现，且官方客户端有 ACE，注入方式需要单独评估。
//!
//! # 用法
//!
//! ```no_run
//! let metadata = il2cpp_metadata::Metadata::open("global-metadata.dat")?;
//! println!("types = {}", metadata.types().len());
//! if let Some(t) = metadata.find_type("Torappu.PlayerData") {
//!     println!("fields = {}", metadata.fields_of(t).len());
//! }
//! # Ok::<(), il2cpp_metadata::Error>(())
//! ```
//!
//! 与二进制绑定配合：
//!
//! ```no_run
//! # use il2cpp_metadata::{Metadata, PeFile, RuntimeView};
//! let metadata = Metadata::open("global-metadata.dat")?;
//! let pe = PeFile::open("GameAssembly.dll")?;
//! let view = RuntimeView::open(&pe, &metadata)?;
//! let ty_index = metadata.find_type_index("Torappu.PlayerData").unwrap();
//! println!("instance size = {:?}", view.type_sizes(ty_index));
//! # Ok::<(), il2cpp_metadata::Error>(())
//! ```

pub mod error;
pub mod header;
pub mod index;
pub mod memory;
pub mod metadata;
pub mod model;
pub mod pe;
pub mod registry;
pub mod strings;

pub use error::{Error, Result};
pub use header::{Header, Section};
pub use index::{Lookup, MethodOwner};
pub use memory::{ProcessMemory, ProcessModule};
pub use metadata::Metadata;
pub use model::{
    Assembly, EventDef, FieldDef, GenericContainer, GenericParameter, Image, MethodDef,
    ParameterDef, PropertyDef, TypeDef,
};
pub use pe::{PeFile, PeSection};
pub use registry::{
    find_metadata_registration, CodeGenModule, CodeRegistration, Il2CppType, MetadataRegistration,
    RuntimeView, TypeDefinitionSizes,
};
pub use strings::StringPool;
