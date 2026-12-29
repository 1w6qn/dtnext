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
