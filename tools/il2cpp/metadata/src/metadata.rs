mod lookup;
mod reader;
mod validation;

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

pub const IMAGE_SIZE: usize = 40;
pub const ASSEMBLY_SIZE: usize = 64;
pub const TYPE_DEF_SIZE: usize = 92;
pub const METHOD_DEF_SIZE: usize = 32;
pub const FIELD_DEF_SIZE: usize = 12;
pub const PARAMETER_DEF_SIZE: usize = 12;
pub const PROPERTY_DEF_SIZE: usize = 20;
pub const EVENT_DEF_SIZE: usize = 24;
pub const GENERIC_CONTAINER_SIZE: usize = 16;
pub const GENERIC_PARAMETER_SIZE: usize = 16;
pub const STRING_LITERAL_SIZE: usize = 8;

#[derive(Debug, Clone, Serialize)]
pub struct StringLiteral {
    /// 字节长度（不是字符数）。
    pub length: u32,
    /// 在 `stringLiteralData` 区段里的偏移。
    pub data_index: i32,
}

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
    pub fn version(&self) -> i32 {
        self.header.version
    }

    /// 装入可选的全名索引，返回已有缓存是否有效。
    pub fn use_cache(&mut self, dir: &Path) -> anyhow::Result<bool> {
        let (index, hit) = crate::cache::load(self, dir)?;
        self.persistent = Some(index);
        Ok(hit)
    }

    pub fn section_bytes(&self, name: &str) -> Option<&[u8]> {
        self.header.bytes(&self.data, name)
    }

    /// 按文件头顺序返回各区段。
    pub fn sections(&self) -> &[crate::header::Section] {
        &self.header.sections
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn strings(&self) -> StringPool<'_> {
        let bytes = self
            .header
            .bytes(&self.data, "string")
            .expect("string 区段已校验");
        StringPool::new(bytes)
    }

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
}

#[derive(Debug, Clone, Copy)]
pub struct MethodRef<'a> {
    pub declaring_type: &'a TypeDef,
    pub method: &'a MethodDef,
}

#[derive(Debug, Clone, Copy)]
pub struct FieldRef<'a> {
    pub declaring_type: &'a TypeDef,
    pub field: &'a FieldDef,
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
