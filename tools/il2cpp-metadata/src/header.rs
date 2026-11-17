//! `global-metadata.dat` 头部。
//!
//! 头部开头固定是 `sanity: u32`（`0xFAB11BAF`）与 `version: i32`，之后是一串
//! `(offset: u32, size: u32)` 区段表。区段表的**字段顺序随版本变化**；本模块只实现
//! 版本 29（对应 Unity 2021.2+ 的 IL2CPP 元数据），顺序与 Unity 的
//! `Il2CppGlobalMetadataHeader` 一致。
//!
//! 版本 29 头部长度 = 8 + 31 × 8 = 256 字节；实测该客户端的 31 个区段首尾相接、
//! 全部落在文件内（见 `Metadata::open` 的校验）。

use crate::error::{Error, Result};

/// `global-metadata.dat` 的固定魔数。
pub const SANITY: u32 = 0xFAB1_1BAF;

/// 已实现的元数据版本。
pub const SUPPORTED_VERSION: i32 = 29;

/// 版本 29 的头部字节数。
pub const HEADER_LEN_V29: usize = 256;

/// 版本 29 的区段名，顺序即头部字段顺序。
pub const SECTION_NAMES_V29: [&str; 31] = [
    "stringLiteral",
    "stringLiteralData",
    "string",
    "events",
    "properties",
    "methods",
    "parameterDefaultValues",
    "fieldDefaultValues",
    "fieldAndParameterDefaultValueData",
    "fieldMarshaledSizes",
    "parameters",
    "fields",
    "genericParameters",
    "genericParameterConstraints",
    "genericContainers",
    "nestedTypes",
    "interfaces",
    "vtableMethods",
    "interfaceOffsets",
    "typeDefinitions",
    "images",
    "assemblies",
    "fieldRefs",
    "referencedAssemblies",
    "attributeData",
    "attributeDataRange",
    "unresolvedVirtualCallParameterTypes",
    "unresolvedVirtualCallParameterRanges",
    "windowsRuntimeTypeNames",
    "windowsRuntimeStrings",
    "exportedTypeDefinitions",
];

/// 头部里的一个区段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Section {
    /// 区段名（与 Unity 头字段同名）。
    pub name: &'static str,
    /// 相对文件开头的字节偏移。
    pub offset: usize,
    /// 区段字节数。
    pub size: usize,
}

impl Section {
    /// 区段末尾偏移。
    pub fn end(&self) -> usize {
        self.offset + self.size
    }
}

/// 解析后的元数据头部。
#[derive(Debug, Clone)]
pub struct Header {
    /// 元数据版本。
    pub version: i32,
    /// 区段表，顺序与文件一致。
    pub sections: Vec<Section>,
}

impl Header {
    /// 从文件字节解析头部并校验区段范围。
    pub fn parse(data: &[u8]) -> Result<Header> {
        if data.len() < 8 {
            return Err(Error::TooSmall { size: data.len() });
        }
        let sanity = u32::from_le_bytes(data[0..4].try_into().expect("4 bytes"));
        if sanity != SANITY {
            return Err(Error::BadSanity { actual: sanity });
        }
        let version = i32::from_le_bytes(data[4..8].try_into().expect("4 bytes"));
        if version != SUPPORTED_VERSION {
            return Err(Error::UnsupportedVersion { version });
        }

        let header_len = HEADER_LEN_V29;
        if data.len() < header_len {
            return Err(Error::ShortHeader {
                version,
                need: header_len,
                actual: data.len(),
            });
        }

        let mut sections = Vec::with_capacity(SECTION_NAMES_V29.len());
        let mut cursor = 8;
        for name in SECTION_NAMES_V29 {
            let offset =
                u32::from_le_bytes(data[cursor..cursor + 4].try_into().expect("header slice"))
                    as usize;
            let size = u32::from_le_bytes(
                data[cursor + 4..cursor + 8]
                    .try_into()
                    .expect("header slice"),
            ) as usize;
            cursor += 8;
            if offset
                .checked_add(size)
                .map_or(true, |end| end > data.len())
            {
                return Err(Error::SectionOutOfBounds {
                    name,
                    offset,
                    size,
                    file: data.len(),
                });
            }
            sections.push(Section { name, offset, size });
        }

        Ok(Header { version, sections })
    }

    /// 按名字取区段。
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.name == name)
    }

    /// 按名字取区段字节切片。
    pub fn bytes<'a>(&self, data: &'a [u8], name: &str) -> Option<&'a [u8]> {
        self.section(name).map(|s| &data[s.offset..s.end()])
    }
}
