//! 元数据解析支持 v29、v31。PC 二进制布局只在 v29 样本上核对过。

pub mod cache;
pub mod error;
pub mod header;
pub mod index;
pub mod layout;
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
