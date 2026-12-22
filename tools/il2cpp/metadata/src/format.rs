pub mod header {
    //! v29 和 v31 共有 31 对字节偏移与长度，使用小端序。两版的方法记录宽度不同。
    //! 布局参照 Perfare/Il2CppDumper 的 Il2CppDumper/Il2Cpp/MetadataClass.cs，
    //! v29 本地样本在头部与首段间另有填充，解析时以表中实际偏移为准。

    use crate::error::{Error, Result};

    pub const SANITY: u32 = 0xFAB1_1BAF;

    pub const SUPPORTED_VERSIONS: [i32; 2] = [29, 31];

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

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Section {
        pub name: &'static str,
        /// 相对文件开头的字节偏移。
        pub offset: usize,
        pub size: usize,
    }

    impl Section {
        pub fn end(&self) -> usize {
            self.offset + self.size
        }
    }

    #[derive(Debug, Clone)]
    pub struct Header {
        pub version: i32,
        /// 区段表，顺序与文件一致。
        pub sections: Vec<Section>,
    }

    impl Header {
        pub fn parse(data: &[u8]) -> Result<Header> {
            if data.len() < 8 {
                return Err(Error::TooSmall { size: data.len() });
            }
            let sanity = u32::from_le_bytes(data[0..4].try_into().expect("4 bytes"));
            if sanity != SANITY {
                return Err(Error::BadSanity { actual: sanity });
            }
            let version = i32::from_le_bytes(data[4..8].try_into().expect("4 bytes"));
            if !SUPPORTED_VERSIONS.contains(&version) {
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
                if (size > 0 && offset < header_len)
                    || offset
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

        pub fn section(&self, name: &str) -> Option<&Section> {
            self.sections.iter().find(|s| s.name == name)
        }

        pub fn bytes<'a>(&self, data: &'a [u8], name: &str) -> Option<&'a [u8]> {
            self.section(name).map(|s| &data[s.offset..s.end()])
        }
    }
}

pub mod layout {
    //! v29 PC x64 离线布局。读取到偏移值与确认整个字段落在所属存储区是两个结论。
    use crate::registry::{type_kind as kind, Il2CppType, RuntimeView, TypeDefinitionSizes};
    use crate::{FieldDef, Metadata, TypeDef};
    use serde::{Deserialize, Serialize};

    const STATIC: u16 = 0x10;
    const LITERAL: u16 = 0x40;
    const HEADER: u32 = 16;

    #[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq, Ord, PartialOrd)]
    #[serde(rename_all = "camelCase")]
    pub enum Storage {
        Instance,
        Static,
        ThreadStatic,
        Literal,
        Unknown,
    }

    #[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Ord, PartialOrd)]
    #[serde(rename_all = "camelCase")]
    pub enum Status {
        Verified,
        NotApplicable,
        Unavailable,
        Invalid,
    }

    #[derive(Clone, Copy, Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct FieldLayout {
        pub storage: Storage,
        pub status: Status,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub reason: Option<&'static str>,
        pub width: Option<u32>,
        pub capacity: Option<u32>,
    }

    impl FieldLayout {
        fn issue(mut self, status: Status, reason: &'static str) -> Self {
            self.status = status;
            self.reason = Some(reason);
            self
        }
    }

    impl RuntimeView<'_> {
        fn field_width(&self, ty: Il2CppType) -> Result<u32, &'static str> {
            match ty.kind {
                kind::BOOLEAN | kind::I1 | kind::U1 => Ok(1),
                kind::CHAR | kind::I2 | kind::U2 => Ok(2),
                kind::I4 | kind::U4 | kind::R4 => Ok(4),
                kind::I8
                | kind::U8
                | kind::R8
                | kind::I
                | kind::U
                | kind::PTR
                | kind::FNPTR
                | kind::BYREF
                | kind::CLASS
                | kind::OBJECT
                | kind::STRING
                | kind::SZARRAY
                | kind::ARRAY => Ok(8),
                // instance_size 包括装箱头，native_size 则可能是编组后的尺寸。
                kind::VALUETYPE => ty
                    .type_definition_index()
                    .and_then(|index| self.type_sizes(index))
                    .and_then(|sizes| sizes.instance_size.checked_sub(HEADER))
                    .filter(|width| *width > 0)
                    .ok_or("value_size_missing"),
                kind::GENERICINST => {
                    let base = self
                        .pe()
                        .pointer_to_rva(ty.data)
                        .and_then(|rva| self.pe().read_pointer_at_rva(rva).ok())
                        .and_then(|ptr| self.type_index_from_pointer(ptr))
                        .and_then(|i| self.read_type(i as u32).ok());
                    match base.map(|t| t.kind) {
                        Some(kind::CLASS) => Ok(8),
                        Some(kind::VALUETYPE) => Err("generic_value_size"),
                        _ => Err("generic_definition_missing"),
                    }
                }
                kind::VAR | kind::MVAR => Err("generic_parameter"),
                _ => Err("unsupported_field_kind"),
            }
        }

        pub fn field_layout(
            &self,
            owner: &TypeDef,
            sizes: Option<TypeDefinitionSizes>,
            field: &FieldDef,
            raw: Option<i32>,
        ) -> FieldLayout {
            use Status::*;
            let mut check = FieldLayout {
                storage: Storage::Unknown,
                status: Unavailable,
                reason: None,
                width: None,
                capacity: None,
            };
            let Ok(ty) = self.read_type(field.type_index as u32) else {
                return check.issue(Unavailable, "field_type_unreadable");
            };
            if ty.attrs & LITERAL != 0 {
                check.storage = Storage::Literal;
                return check.issue(NotApplicable, "literal");
            }
            check.storage = if ty.attrs & STATIC == 0 {
                Storage::Instance
            } else if raw.is_some_and(|offset| offset < 0) {
                Storage::ThreadStatic
            } else {
                Storage::Static
            };
            let Some(raw) = raw else {
                return check.issue(Unavailable, "offset_missing");
            };
            let Some(sizes) = sizes else {
                return check.issue(Unavailable, "size_missing");
            };
            // 开放泛型的空值类型也可能有非零装箱尺寸，静态槽仍按具体实例化单独分配。
            if owner.generic_container_index >= 0
                && (sizes.instance_size == 0
                    || (check.storage == Storage::Static && sizes.static_fields_size == 0)
                    || (check.storage == Storage::ThreadStatic
                        && sizes.thread_static_fields_size == 0))
            {
                return check.issue(Unavailable, "open_generic_layout");
            }
            // 此构建的线程静态槽使用最高位标记，-1 需要运行时确定，不能按普通负偏移解释。
            if raw == -1 {
                return check.issue(Unavailable, "runtime_offset");
            }
            let (start, capacity) = match check.storage {
                Storage::Instance => {
                    if raw < HEADER as i32 {
                        return check.issue(Invalid, "inside_object_header");
                    }
                    (raw as u32, Some(sizes.instance_size))
                }
                Storage::Static => (raw as u32, u32::try_from(sizes.static_fields_size).ok()),
                Storage::ThreadStatic => (
                    (raw as u32) & 0x7fff_ffff,
                    u32::try_from(sizes.thread_static_fields_size).ok(),
                ),
                _ => unreachable!(),
            };
            check.capacity = capacity;
            let Some(capacity) = capacity else {
                return check.issue(Unavailable, "storage_size_missing");
            };
            if start >= capacity {
                return check.issue(Invalid, "offset_out_of_bounds");
            }
            let width = match self.field_width(ty) {
                Ok(width) => width,
                Err(reason) => return check.issue(Unavailable, reason),
            };
            check.width = Some(width);
            if width > capacity - start {
                return check.issue(Invalid, "field_end_out_of_bounds");
            }
            check.status = Verified;
            check
        }
    }

    /// 空槽只能按定义标记分类，不能推断此方法在运行时没有实现。
    pub(crate) fn empty_method_reason(md: &Metadata, index: usize) -> &'static str {
        let method = &md.methods()[index];
        if method.flags & 0x0400 != 0 {
            "abstract_method"
        } else if method.flags & 0x2000 != 0 {
            "pinvoke_method"
        } else if method.iflags & 0x1000 != 0 {
            "internal_call"
        } else if method.iflags & 3 == 3 {
            "runtime_method"
        } else if method.generic_container >= 0 {
            "generic_method"
        } else if md
            .types()
            .get(method.declaring_type as usize)
            .is_some_and(|ty| ty.generic_container_index >= 0)
        {
            "generic_owner"
        } else {
            "no_native_body"
        }
    }
}

pub mod strings {
    //! 字符串下标是池内的字节偏移，字符串以 NUL 结束。

    use crate::error::{Error, Result};

    #[derive(Debug, Clone, Copy)]
    pub struct StringPool<'a> {
        data: &'a [u8],
    }

    impl<'a> StringPool<'a> {
        pub fn new(data: &'a [u8]) -> Self {
            StringPool { data }
        }

        pub fn len(&self) -> usize {
            self.data.len()
        }

        pub fn is_empty(&self) -> bool {
            self.data.is_empty()
        }

        /// 取字符串；下标越界、缺少终止符或不是 UTF-8 都返回可读错误。
        pub fn get(&self, index: u32) -> Result<&'a str> {
            let start = index as usize;
            if start >= self.data.len() {
                return Err(Error::BadStringIndex {
                    index,
                    pool: self.data.len(),
                });
            }
            let tail = &self.data[start..];
            let Some(nul) = tail.iter().position(|b| *b == 0) else {
                return Err(Error::UnterminatedString { index });
            };
            std::str::from_utf8(&tail[..nul]).map_err(|_| Error::InvalidUtf8String { index })
        }

        pub fn get_opt(&self, index: u32) -> Option<&'a str> {
            self.get(index).ok()
        }

        pub fn get_lossy(&self, index: u32) -> String {
            self.get_lossy_ref(index).into_owned()
        }

        /// 有效 UTF-8 直接借用池中内容，只有替换非法字节或展示错误时才分配。
        pub fn get_lossy_ref(&self, index: u32) -> std::borrow::Cow<'a, str> {
            let start = index as usize;
            if start >= self.data.len() {
                return format!("<bad string {index:#x}>").into();
            }
            let tail = &self.data[start..];
            let end = tail.iter().position(|b| *b == 0).unwrap_or(tail.len());
            String::from_utf8_lossy(&tail[..end])
        }

        pub fn find(&self, name: &str) -> Option<u32> {
            let needle = name.as_bytes();
            let mut start = 0usize;
            while start < self.data.len() {
                let Some(nul) = self.data[start..].iter().position(|b| *b == 0) else {
                    break;
                };
                if &self.data[start..start + nul] == needle {
                    return Some(start as u32);
                }
                start += nul + 1;
            }
            None
        }

        pub fn all(&self) -> Vec<(u32, &'a str)> {
            self.iter().collect()
        }

        /// 惰性遍历以 NUL 结尾的有效字符串，保留原始字节偏移。
        pub fn iter(&self) -> impl Iterator<Item = (u32, &'a str)> + 'a {
            let data = self.data;
            let mut start = 0usize;
            std::iter::from_fn(move || {
                while start < data.len() {
                    let offset = start;
                    let len = data[offset..].iter().position(|&b| b == 0)?;
                    start += len + 1;
                    if let Ok(text) = std::str::from_utf8(&data[offset..offset + len]) {
                        return Some((offset as u32, text));
                    }
                }
                None
            })
        }
    }
}
