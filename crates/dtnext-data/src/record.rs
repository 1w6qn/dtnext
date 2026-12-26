//! 字段访问直接借用 mmap 或自定义内容中的值。FlatBuffers 按不可信字节读取，
//! 越界时返回 None。

use std::fmt;

use serde_json::Value;

mod json;
mod validation;

pub use json::{JsonFormat, JsonProjection};
pub(crate) use validation::validate_json_record;

use crate::fbo::{
    field_pos, read_int, read_table, string_bytes, u16le, vector_layout, vtable, word,
};
use crate::schema::{ClassDef, FieldType, Kind, Schema, SchemaField};

const JSON_MAX_DEPTH: usize = 40;
const JSON_MAX_VALUES: usize = 1_000_000;

#[derive(Clone, Copy)]
enum ValueRef<'a> {
    FlatBuffer { buf: &'a [u8], pos: usize },
    Json(&'a Value),
}

#[derive(Clone, Copy)]
pub struct Record<'a> {
    source: ValueRef<'a>,
    class: &'a ClassDef,
    schema: &'a Schema,
}

impl fmt::Debug for Record<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Record")
            .field("class", &self.class.name)
            .field("pos", &self.pos())
            .finish()
    }
}

impl<'a> Record<'a> {
    pub fn root(buf: &'a [u8], class: &'a ClassDef, schema: &'a Schema) -> Option<Self> {
        Self::new(buf, crate::fbo::root_table(buf)?, class, schema)
    }

    pub fn new(buf: &'a [u8], pos: usize, class: &'a ClassDef, schema: &'a Schema) -> Option<Self> {
        vtable(buf, pos)?;
        Some(Self {
            source: ValueRef::FlatBuffer { buf, pos },
            class,
            schema,
        })
    }

    pub(crate) fn from_json(
        value: &'a Value,
        class: &'a ClassDef,
        schema: &'a Schema,
    ) -> Option<Self> {
        value.as_object()?;
        Some(Self {
            source: ValueRef::Json(value),
            class,
            schema,
        })
    }

    pub fn class(&self) -> &'a ClassDef {
        self.class
    }

    pub fn class_name(&self) -> &'a str {
        &self.class.name
    }

    /// FlatBuffers 表的位置，自定义内容记录返回 0。
    pub fn pos(&self) -> usize {
        match self.source {
            ValueRef::FlatBuffer { pos, .. } => pos,
            ValueRef::Json(_) => 0,
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.field_value(name).is_some()
    }

    fn field_value(&self, name: &str) -> Option<(ValueRef<'a>, &'a SchemaField)> {
        let field = self.class.field(name)?;
        let value = match self.source {
            ValueRef::FlatBuffer { buf, pos } => ValueRef::FlatBuffer {
                buf,
                pos: field_pos(buf, pos, field.slot)?,
            },
            ValueRef::Json(object) => ValueRef::Json(object.get(name).filter(|v| !v.is_null())?),
        };
        Some((value, field))
    }

    fn scalar(&self, name: &str, kind: Kind) -> Option<ValueRef<'a>> {
        let (value, field) = self.field_value(name)?;
        (field.kind == FieldType::Scalar(kind)).then_some(value)
    }

    pub fn str(&self, name: &str) -> Option<&'a str> {
        self.scalar(name, Kind::Str)?.str()
    }

    pub fn nonempty_str(&self, name: &str) -> Option<&'a str> {
        self.str(name).filter(|value| !value.is_empty())
    }

    pub fn i64(&self, name: &str) -> Option<i64> {
        let (value, field) = self.field_value(name)?;
        match field.kind {
            FieldType::Scalar(Kind::Int(width)) => value.i64(&field.ty, width),
            _ => None,
        }
    }

    pub fn i64_or_zero(&self, name: &str) -> i64 {
        self.i64(name).unwrap_or_default()
    }

    pub fn f32(&self, name: &str) -> Option<f32> {
        self.scalar(name, Kind::F32)?.f32()
    }

    pub fn f64(&self, name: &str) -> Option<f64> {
        self.scalar(name, Kind::F64)?.f64()
    }

    pub fn bool(&self, name: &str) -> Option<bool> {
        self.scalar(name, Kind::Bool)?.bool()
    }

    /// 只有 schema 已声明、物理槽位省略的标量才取原生零值。
    fn native_scalar(&self, field: &SchemaField, width: usize) -> Option<Option<ValueRef<'a>>> {
        match self.source {
            ValueRef::FlatBuffer { buf, pos } => {
                let slots = vtable(buf, pos)?;
                let size = usize::from(u16le(slots, 2)?);
                buf.get(pos..)?.get(..size)?;
                if size < 4 || slots.len() % 2 != 0 {
                    return None;
                }
                if field.slot >= slots.len() {
                    return Some(None);
                }
                let off = usize::from(u16le(slots, field.slot)?);
                if off == 0 {
                    return Some(None);
                }
                if off < 4 || off.checked_add(width)? > size {
                    return None;
                }
                Some(Some(ValueRef::FlatBuffer {
                    buf,
                    pos: pos.checked_add(off)?,
                }))
            }
            ValueRef::Json(object) => Some(Some(ValueRef::Json(object.get(&field.name)?))),
        }
    }

    pub fn native_bool(&self, name: &str) -> Option<bool> {
        let field = self.class.field(name)?;
        if field.kind != FieldType::Scalar(Kind::Bool) {
            return None;
        }
        match self.native_scalar(field, 1)? {
            None => Some(false),
            Some(ValueRef::FlatBuffer { buf, pos }) => match buf.get(pos)? {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            },
            Some(ValueRef::Json(value)) => value.as_bool(),
        }
    }

    pub fn native_i64(&self, name: &str) -> Option<i64> {
        let field = self.class.field(name)?;
        let FieldType::Scalar(Kind::Int(width)) = field.kind else {
            return None;
        };
        match self.native_scalar(field, usize::from(width))? {
            Some(value) => value.i64(&field.ty, width),
            None => Some(0),
        }
    }

    pub fn native_enum_i32(&self, name: &str) -> Option<i64> {
        let field = self.class.field(name)?;
        if field.ty != "enum" {
            return None;
        }
        self.native_i64(name)
    }

    pub fn table(&self, name: &str) -> Option<Record<'a>> {
        let (value, field) = self.field_value(name)?;
        if field.kind != FieldType::Scalar(Kind::Table) {
            return None;
        }
        let class_name = field.class.as_deref()?;
        let class = self.schema.class(class_name)?;
        value.table(class, self.schema)
    }

    pub fn list(&self, name: &str) -> Option<List<'a>> {
        let (value, field) = self.field_value(name)?;
        let FieldType::List(kind) = field.kind else {
            return None;
        };
        let class = match &field.class {
            Some(name) => Some(self.schema.class(name)?),
            None => None,
        };
        value.list(kind, field.element_type(), class, self.schema)
    }

    /// FBO 用单字段包装表保存每一行，自定义 JSON 直接使用二维数组。
    pub fn nested_lists(&self, name: &str) -> Option<Vec<List<'a>>> {
        let (value, field) = self.field_value(name)?;
        let FieldType::NestedList(kind) = field.kind else {
            return None;
        };
        let class = match &field.class {
            Some(name) => Some(self.schema.class(name)?),
            None => None,
        };
        let ty = field.element_type();
        let outer = value.list(Kind::Table, ty, None, self.schema)?;
        (0..outer.len())
            .map(|i| {
                let row = match outer.elem(i)? {
                    ValueRef::Json(row) => ValueRef::Json(row),
                    ValueRef::FlatBuffer { buf, pos } => {
                        let wrapper = read_table(buf, pos)?;
                        let slots = vtable(buf, wrapper)?;
                        if slots.len() == 4 || u16le(slots, 4)? == 0 {
                            return Some(List {
                                source: ListSource::Empty,
                                kind,
                                class,
                                schema: self.schema,
                            });
                        }
                        ValueRef::FlatBuffer {
                            buf,
                            pos: field_pos(buf, wrapper, 4)?,
                        }
                    }
                };
                row.list(kind, ty, class, self.schema)
            })
            .collect()
    }

    pub fn int_lists(&self, name: &str) -> Option<Vec<Vec<i64>>> {
        if !matches!(
            self.class.field(name)?.kind,
            FieldType::NestedList(Kind::Int(_))
        ) {
            return None;
        }
        self.nested_lists(name)?
            .into_iter()
            .map(|row| (0..row.len()).map(|i| row.i64(i)).collect())
            .collect()
    }

    pub fn record_lists(&self, name: &str) -> Option<Vec<Vec<Record<'a>>>> {
        if self.class.field(name)?.kind != FieldType::NestedList(Kind::Table) {
            return None;
        }
        self.nested_lists(name)?
            .into_iter()
            .map(|row| (0..row.len()).map(|i| row.table(i)).collect())
            .collect()
    }

    /// 缺失列表视为空，跳过不能读取为表的条目。
    pub fn records(self, name: &str) -> impl Iterator<Item = Record<'a>> + Clone {
        rows(self.list(name))
    }

    /// 嵌套字典只取首个匹配键，即使该项缺少 Value。
    pub fn dict_record(&self, name: &str, key: &str) -> Option<Record<'a>> {
        self.list(name)?.find_by_str("Key", key)?.table("Value")
    }

    /// 用于按位置再次读取的缓存。跳过坏行时下标仍指向原始向量。
    pub fn record_positions(self, name: &str) -> impl Iterator<Item = (usize, Record<'a>)> + Clone {
        self.list(name).into_iter().flat_map(List::record_positions)
    }

    pub fn json(&self) -> Option<Value> {
        JsonFormat::Default.record(*self)
    }
}

#[derive(Clone, Copy)]
enum ListSource<'a> {
    Empty,
    FlatBuffer {
        buf: &'a [u8],
        start: usize,
        len: usize,
        stride: usize,
    },
    Json {
        values: &'a [Value],
        ty: &'a str,
    },
}

#[derive(Clone, Copy)]
pub struct List<'a> {
    source: ListSource<'a>,
    kind: Kind,
    class: Option<&'a ClassDef>,
    schema: &'a Schema,
}

/// 可选列表按原序跳过不可读项。需要保留位置或拒绝坏行时应按下标读取。
pub fn rows(list: Option<List<'_>>) -> impl Iterator<Item = Record<'_>> + Clone {
    list.into_iter().flat_map(List::records)
}

pub fn strings(list: Option<List<'_>>) -> impl Iterator<Item = &str> {
    list.into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.str(index)))
}

/// 只遍历键和值均可读的行，保留重复键。
pub fn key_values(list: Option<List<'_>>) -> impl Iterator<Item = (&str, Record<'_>)> {
    rows(list).filter_map(|row| Some((row.str("Key")?, row.table("Value")?)))
}

impl<'a> List<'a> {
    /// 按原始顺序遍历可读表项。需要保留位置或拒绝坏项时应逐项调用 table。
    pub fn records(self) -> impl Iterator<Item = Record<'a>> + Clone {
        self.record_positions().map(|(_, row)| row)
    }

    pub fn record_positions(self) -> impl Iterator<Item = (usize, Record<'a>)> + Clone {
        (0..self.len()).filter_map(move |i| Some((i, self.table(i)?)))
    }

    pub fn find_by_str(self, field: &str, value: &str) -> Option<Record<'a>> {
        self.records().find(|row| row.str(field) == Some(value))
    }

    pub(crate) fn from_vector(
        buf: &'a [u8],
        pos: usize,
        kind: Kind,
        class: Option<&'a ClassDef>,
        schema: &'a Schema,
    ) -> Option<Self> {
        let stride = match kind {
            Kind::Str | Kind::Table | Kind::F32 => 4,
            Kind::Bool => 1,
            Kind::F64 => 8,
            Kind::Int(width) => usize::from(width),
            Kind::Unknown => return None,
        };
        let (len, start) = vector_layout(buf, pos, stride)?;
        Some(Self {
            source: ListSource::FlatBuffer {
                buf,
                start,
                len,
                stride,
            },
            kind,
            class,
            schema,
        })
    }

    pub fn len(&self) -> usize {
        match self.source {
            ListSource::Empty => 0,
            ListSource::FlatBuffer { len, .. } => len,
            ListSource::Json { values, .. } => values.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn elem(&self, i: usize) -> Option<ValueRef<'a>> {
        match self.source {
            ListSource::Empty => None,
            ListSource::FlatBuffer {
                buf,
                start,
                len,
                stride,
            } => {
                if i >= len {
                    return None;
                }
                Some(ValueRef::FlatBuffer {
                    buf,
                    pos: start + i * stride,
                })
            }
            ListSource::Json { values, .. } => Some(ValueRef::Json(values.get(i)?)),
        }
    }

    fn typed_elem(&self, i: usize, kind: Kind) -> Option<ValueRef<'a>> {
        if self.kind != kind {
            return None;
        }
        self.elem(i)
    }

    pub fn str(&self, i: usize) -> Option<&'a str> {
        self.typed_elem(i, Kind::Str)?.str()
    }

    pub fn i64(&self, i: usize) -> Option<i64> {
        let Kind::Int(width) = self.kind else {
            return None;
        };
        let ty = match self.source {
            ListSource::Empty => return None,
            ListSource::FlatBuffer { .. } => "",
            ListSource::Json { ty, .. } => ty,
        };
        self.elem(i)?.i64(ty, width)
    }

    pub fn f32(&self, i: usize) -> Option<f32> {
        self.typed_elem(i, Kind::F32)?.f32()
    }

    pub fn bool(&self, i: usize) -> Option<bool> {
        self.typed_elem(i, Kind::Bool)?.bool()
    }

    pub fn f64(&self, i: usize) -> Option<f64> {
        self.typed_elem(i, Kind::F64)?.f64()
    }

    pub fn table(&self, i: usize) -> Option<Record<'a>> {
        self.typed_elem(i, Kind::Table)?
            .table(self.class?, self.schema)
    }
}

impl<'a> ValueRef<'a> {
    fn str(self) -> Option<&'a str> {
        match self {
            Self::FlatBuffer { buf, pos } => std::str::from_utf8(string_bytes(buf, pos)?).ok(),
            Self::Json(value) => value.as_str(),
        }
    }

    fn bool(self) -> Option<bool> {
        match self {
            Self::FlatBuffer { buf, pos } => buf.get(pos).map(|byte| *byte != 0),
            Self::Json(value) => value.as_bool(),
        }
    }

    fn i64(self, ty: &str, width: u8) -> Option<i64> {
        match self {
            Self::FlatBuffer { buf, pos } => read_int(buf, pos, width),
            Self::Json(value) => json_int(value, ty, width),
        }
    }

    fn f32(self) -> Option<f32> {
        match self {
            Self::FlatBuffer { buf, pos } => Some(f32::from_le_bytes(word(buf, pos)?)),
            Self::Json(value) => {
                let number = value.as_f64()? as f32;
                number.is_finite().then_some(number)
            }
        }
    }

    fn f64(self) -> Option<f64> {
        match self {
            Self::FlatBuffer { buf, pos } => Some(f64::from_le_bytes(word(buf, pos)?)),
            Self::Json(value) => value.as_f64(),
        }
    }

    fn table(self, class: &'a ClassDef, schema: &'a Schema) -> Option<Record<'a>> {
        match self {
            Self::FlatBuffer { buf, pos } => Record::new(buf, read_table(buf, pos)?, class, schema),
            Self::Json(value) => Record::from_json(value, class, schema),
        }
    }

    fn list(
        self,
        kind: Kind,
        ty: &'a str,
        class: Option<&'a ClassDef>,
        schema: &'a Schema,
    ) -> Option<List<'a>> {
        match self {
            Self::FlatBuffer { buf, pos } => {
                List::from_vector(buf, read_table(buf, pos)?, kind, class, schema)
            }
            Self::Json(value) => Some(List {
                source: ListSource::Json {
                    values: value.as_array()?,
                    ty,
                },
                kind,
                class,
                schema,
            }),
        }
    }
}

fn json_int(value: &Value, ty: &str, width: u8) -> Option<i64> {
    // Match the signed i64 interpretation of the underlying FlatBuffers bits.
    Some(match ty {
        "ubyte" | "uint8" => u8::try_from(value.as_u64()?).ok()? as i8 as i64,
        "ushort" | "uint16" => u16::try_from(value.as_u64()?).ok()? as i16 as i64,
        "uint" | "uint32" => u32::try_from(value.as_u64()?).ok()? as i32 as i64,
        "ulong" | "uint64" => value.as_u64()? as i64,
        _ => {
            let number = value.as_i64()?;
            match width {
                1 => i8::try_from(number).ok()? as i64,
                2 => i16::try_from(number).ok()? as i64,
                4 => i32::try_from(number).ok()? as i64,
                8 => number,
                _ => return None,
            }
        }
    })
}
