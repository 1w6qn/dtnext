//! 字段访问直接借用 mmap 或自定义内容中的值。FlatBuffers 按不可信字节读取，
//! 越界时返回 None。

use std::fmt;

use anyhow::{bail, ensure, Context, Result};
use serde_json::{Map, Value};

use crate::fbo::{field_pos, read_int, read_table, string_bytes, u16le, vector_layout, vtable, word};
use crate::schema::{ClassDef, Kind, Schema, SchemaField};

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
        (field.kind == kind).then_some(value)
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
            Kind::Int(width) => value.i64(&field.ty, width),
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

    /// In explicitly zero-default native fields, absence of a physical slot is
    /// different from absence of the field in the schema or an invalid value.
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
                Some(Some(ValueRef::FlatBuffer { buf, pos: pos.checked_add(off)? }))
            }
            ValueRef::Json(object) => Some(Some(ValueRef::Json(object.get(&field.name)?))),
        }
    }

    pub fn native_bool(&self, name: &str) -> Option<bool> {
        let field = self.class.field(name)?;
        if field.kind != Kind::Bool { return None; }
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

    pub fn native_enum_i32(&self, name: &str) -> Option<i64> {
        let field = self.class.field(name)?;
        if field.ty != "enum" { return None; }
        match self.native_scalar(field, 4)? {
            None => Some(0),
            Some(ValueRef::FlatBuffer { buf, pos }) => read_int(buf, pos, 4),
            Some(ValueRef::Json(value)) => i32::try_from(value.as_i64()?).ok().map(i64::from),
        }
    }

    pub fn table(&self, name: &str) -> Option<Record<'a>> {
        let (value, field) = self.field_value(name)?;
        if field.kind != Kind::Table {
            return None;
        }
        let class_name = field.class.as_deref()?;
        let class = self.schema.class(class_name)?;
        value.table(class, self.schema)
    }

    /// 内层整数列表存放在只有一个向量字段的子表中。
    /// vtable 可在子表之后，因此 soffset 必须按有符号数读取。
    pub fn int_lists(&self, name: &str) -> Option<Vec<Vec<i64>>> {
        let (value, field) = self.field_value(name)?;
        let (inner, width) = int_list_type(&field.ty)?;
        let (buf, pos) = match value {
            ValueRef::FlatBuffer { buf, pos } => (buf, pos),
            ValueRef::Json(value) => {
                return value
                    .as_array()?
                    .iter()
                    .map(|row| {
                        row.as_array()?
                            .iter()
                            .map(|elem| json_int(elem, inner, width))
                            .collect()
                    })
                    .collect();
            }
        };
        let (len, start) = vector_layout(buf, read_table(buf, pos)?, 4)?;
        let mut rows: Vec<Vec<i64>> = Vec::with_capacity(len);
        for row in 0..len {
            let elem = start + row * 4;
            let table = read_table(buf, elem)?;
            let entry = usize::from(u16le(vtable(buf, table)?, 4)?);
            if entry == 0 {
                rows.push(Vec::new());
                continue;
            }
            let field_pos = table.checked_add(entry)?;
            let (inner_len, inner_start) =
                vector_layout(buf, read_table(buf, field_pos)?, usize::from(width))?;
            let mut values: Vec<i64> = Vec::with_capacity(inner_len);
            for index in 0..inner_len {
                let off = inner_start + index * usize::from(width);
                values.push(read_int(buf, off, width)?);
            }
            rows.push(values);
        }
        Some(rows)
    }
    /// Schema convention vec:list_clz_X: a vector of wrappers, each containing one vector of X in slot 4.
    pub fn record_lists(&self, name: &str) -> Option<Vec<Vec<Record<'a>>>> {
        let (value, field) = self.field_value(name)?;
        let ty = field.ty.strip_prefix("vec:list_")?;
        if !ty.starts_with("clz_") { return None; }
        let class = self.schema.class(ty)?;
        match value {
            ValueRef::Json(v) => v.as_array()?.iter().map(|group| {
                group.as_array()?.iter().map(|v| Record::from_json(v, class, self.schema)).collect()
            }).collect(),
            ValueRef::FlatBuffer { buf, pos } => {
                let (n, start) = vector_layout(buf, read_table(buf, pos)?, 4)?;
                let mut groups = Vec::with_capacity(n);
                for i in 0..n {
                    let wrapper = read_table(buf, start + i * 4)?;
                    vtable(buf, wrapper)?;
                    let mut group = Vec::new();
                    if let Some(slot) = field_pos(buf, wrapper, 4) {
                        let (m, first) = vector_layout(buf, read_table(buf, slot)?, 4)?;
                        for j in 0..m {
                            group.push(Record::new(buf, read_table(buf, first + j*4)?, class, self.schema)?);
                        }
                    }
                    groups.push(group);
                }
                Some(groups)
            }
        }
    }

    /// Dictionary values exported as `list_string` use a direct FlatBuffers string vector.
    pub fn string_list(&self, name: &str) -> Option<List<'a>> {
        let (value, field) = self.field_value(name)?;
        if field.ty == "list_string" {
            return value.list(Kind::VecStr, &field.ty, None, self.schema);
        }
        self.list_field(value, field)
    }

    pub fn list(&self, name: &str) -> Option<List<'a>> {
        let (value, field) = self.field_value(name)?;
        self.list_field(value, field)
    }

    /// 缺失列表视为空，跳过不能读取为表的条目。
    pub fn records(self, name: &str) -> impl Iterator<Item = Record<'a>> + Clone {
        rows(self.list(name))
    }

    /// 嵌套字典只取首个匹配键，即使该项缺少 Value。
    pub fn dict_record(&self, name: &str, key: &str) -> Option<Record<'a>> {
        self.list(name)?.find_by_str("Key", key)?.table("Value")
    }

    fn list_field(&self, value: ValueRef<'a>, field: &'a SchemaField) -> Option<List<'a>> {
        let class = match field.kind {
            Kind::VecTable => {
                let class_name = field.class.as_deref()?;
                Some(self.schema.class(class_name)?)
            }
            Kind::VecStr | Kind::VecF32 | Kind::VecF64 | Kind::VecBool | Kind::VecInt(_) => None,
            _ => return None,
        };
        value.list(field.kind, &field.ty, class, self.schema)
    }

    /// Materialize a nested content record once for rules that traverse many
    /// dictionaries. Dictionary keys keep their original spelling.
    pub fn json(&self) -> Option<Value> {
        let mut remaining = JSON_MAX_VALUES;
        self.json_within(0, &mut remaining)
    }

    fn json_within(&self, depth: usize, remaining: &mut usize) -> Option<Value> {
        if depth >= JSON_MAX_DEPTH || *remaining == 0 {
            return None;
        }
        *remaining -= 1;
        let entries = self.class.fields.iter().map(|field| {
            let mut key = field.name.clone();
            if let Some(first) = key.get_mut(..1) {
                first.make_ascii_lowercase();
            }
            Some((key, self.field_json(field, depth + 1, remaining)?))
        });
        Some(Value::Object(entries.collect::<Option<Map<_, _>>>()?))
    }

    fn field_json(
        &self,
        field: &SchemaField,
        depth: usize,
        remaining: &mut usize,
    ) -> Option<Value> {
        let name = &field.name;
        let dictionary = field.ty.starts_with("vec:dict__");
        let json_source = matches!(self.source, ValueRef::Json(_));
        let kind = if json_source && field.ty == "list_string" {
            Kind::VecStr
        } else {
            field.kind
        };
        Some(match kind {
            Kind::Str => self.str(name).map_or(Value::Null, Value::from),
            Kind::Bool => Value::from(self.bool(name).unwrap_or_default()),
            Kind::Int(_) => Value::from(self.i64(name).unwrap_or_default()),
            Kind::F32 => Value::from(self.f32(name).unwrap_or_default()),
            Kind::F64 => Value::from(
                self.field_value(name)
                    .and_then(|(value, _)| value.f64())
                    .unwrap_or_default(),
            ),
            Kind::Table => match self.table(name) {
                Some(table) => table.json_within(depth, remaining)?,
                None => Value::Null,
            },
            Kind::Unknown
                if field.ty == "vec:list_int"
                    || json_source && int_list_type(&field.ty).is_some() =>
            {
                serde_json::to_value(self.int_lists(name).unwrap_or_default()).ok()?
            }
            Kind::Unknown => Value::Null,
            _ => {
                let list = self.string_list(name);
                let count = list.map_or(0, |list| list.len());
                *remaining = remaining.checked_sub(count)?;
                if dictionary {
                    let mut map = Map::new();
                    if let Some(list) = list {
                        for index in 0..count {
                            let entry = list.table(index)?;
                            let key = if let Some(key) = entry.str("Key") {
                                key.to_owned()
                            } else {
                                entry.i64("Key").unwrap_or_default().to_string()
                            };
                            let value = entry.class.field("Value")?;
                            map.insert(key, entry.field_json(value, depth + 1, remaining)?);
                        }
                    }
                    Value::Object(map)
                } else {
                    let mut rows = Vec::with_capacity(count);
                    if let Some(list) = list {
                        for index in 0..count {
                            let value = match kind {
                                Kind::VecTable => {
                                    list.table(index)?.json_within(depth, remaining)?
                                }
                                Kind::VecStr => Value::from(list.str(index)?),
                                Kind::VecBool => Value::from(list.bool(index)?),
                                Kind::VecInt(_) => Value::from(list.i64(index)?),
                                Kind::VecF32 => Value::from(list.f32(index)?),
                                Kind::VecF64 => Value::from(list.f64(index)?),
                                _ => return None,
                            };
                            rows.push(value);
                        }
                    }
                    Value::Array(rows)
                }
            }
        })
    }
}

#[derive(Clone, Copy)]
enum ListSource<'a> {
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
        (0..self.len()).filter_map(move |index| self.table(index))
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
        let stride = elem_stride(kind)?;
        let (len, start) = vector_layout(buf, pos, stride)?;
        Some(Self {
            source: ListSource::FlatBuffer { buf, start, len, stride },
            kind,
            class,
            schema,
        })
    }

    pub fn len(&self) -> usize {
        match self.source {
            ListSource::FlatBuffer { len, .. } => len,
            ListSource::Json { values, .. } => values.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn elem(&self, i: usize) -> Option<ValueRef<'a>> {
        match self.source {
            ListSource::FlatBuffer { buf, start, len, stride } => {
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
        self.typed_elem(i, Kind::VecStr)?.str()
    }

    pub fn i64(&self, i: usize) -> Option<i64> {
        let Kind::VecInt(width) = self.kind else {
            return None;
        };
        let ty = match self.source {
            ListSource::FlatBuffer { .. } => "",
            ListSource::Json { ty, .. } => ty,
        };
        self.elem(i)?.i64(ty, width)
    }

    pub fn f32(&self, i: usize) -> Option<f32> {
        self.typed_elem(i, Kind::VecF32)?.f32()
    }

    pub fn bool(&self, i: usize) -> Option<bool> {
        self.typed_elem(i, Kind::VecBool)?.bool()
    }

    pub fn f64(&self, i: usize) -> Option<f64> {
        self.typed_elem(i, Kind::VecF64)?.f64()
    }

    pub fn table(&self, i: usize) -> Option<Record<'a>> {
        self.typed_elem(i, Kind::VecTable)?.table(self.class?, self.schema)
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
                    ty: ty.strip_prefix("vec:").unwrap_or(ty),
                },
                kind,
                class,
                schema,
            }),
        }
    }
}

pub(crate) fn validate_json_record(value: &Value, class: &ClassDef, schema: &Schema) -> Result<()> {
    JsonValidator {
        schema,
        remaining: JSON_MAX_VALUES,
    }
    .record(value, class, "$", 0)
}

struct JsonValidator<'a> {
    schema: &'a Schema,
    remaining: usize,
}

impl JsonValidator<'_> {
    fn record(&mut self, value: &Value, class: &ClassDef, path: &str, depth: usize) -> Result<()> {
        ensure!(
            depth < JSON_MAX_DEPTH,
            "{path}: record nesting exceeds {JSON_MAX_DEPTH}"
        );
        self.count(1, path)?;
        let object = value
            .as_object()
            .with_context(|| format!("{path}: expected object for {}", class.name))?;
        if class.name.starts_with("dict__") {
            ensure!(
                object.get("Key").is_some_and(|key| !key.is_null()),
                "{path}.Key: dictionary key is required"
            );
            ensure!(
                object.contains_key("Value"),
                "{path}.Value: dictionary value is required"
            );
        }
        for (name, value) in object {
            let field = class
                .field(name)
                .with_context(|| format!("{path}.{name}: unknown field for {}", class.name))?;
            self.field(value, field, &format!("{path}.{name}"), depth + 1)?;
        }
        Ok(())
    }

    fn field(
        &mut self,
        value: &Value,
        field: &SchemaField,
        path: &str,
        depth: usize,
    ) -> Result<()> {
        let elem_kind = match field.kind {
            Kind::VecStr => Some(Kind::Str),
            Kind::VecBool => Some(Kind::Bool),
            Kind::VecF32 => Some(Kind::F32),
            Kind::VecF64 => Some(Kind::F64),
            Kind::VecInt(width) => Some(Kind::Int(width)),
            Kind::VecTable => Some(Kind::Table),
            Kind::Unknown if field.ty == "list_string" => Some(Kind::Str),
            _ => None,
        };
        let int_list = int_list_type(&field.ty);
        if value.is_null() {
            ensure!(
                matches!(field.kind, Kind::Str | Kind::Table)
                    || elem_kind.is_some()
                    || int_list.is_some(),
                "{path}: expected {}, got null",
                field.ty
            );
            return Ok(());
        }
        if let Some((ty, width)) = int_list {
            for (i, row) in self.array(value, path)?.iter().enumerate() {
                let row_path = format!("{path}[{i}]");
                for (j, value) in self.array(row, &row_path)?.iter().enumerate() {
                    ensure!(
                        json_int(value, ty, width).is_some(),
                        "{row_path}[{j}]: expected {ty}"
                    );
                }
            }
            return Ok(());
        }
        let class = field.class.as_deref();
        if let Some(kind) = elem_kind {
            let ty = field.ty.strip_prefix("vec:").unwrap_or("string");
            for (index, elem) in self.array(value, path)?.iter().enumerate() {
                self.value(elem, kind, ty, class, &format!("{path}[{index}]"), depth)?;
            }
            return Ok(());
        }
        self.value(value, field.kind, &field.ty, class, path, depth)
    }

    fn value(
        &mut self,
        value: &Value,
        kind: Kind,
        ty: &str,
        class: Option<&str>,
        path: &str,
        depth: usize,
    ) -> Result<()> {
        let value_ref = ValueRef::Json(value);
        let valid = match kind {
            Kind::Str => value_ref.str().is_some(),
            Kind::Bool => value_ref.bool().is_some(),
            Kind::F32 => value_ref.f32().is_some(),
            Kind::F64 => value_ref.f64().is_some(),
            Kind::Int(width) => value_ref.i64(ty, width).is_some(),
            Kind::Table => {
                let class = class
                    .and_then(|name| self.schema.class(name))
                    .with_context(|| format!("{path}: missing schema for {ty}"))?;
                return self.record(value, class, path, depth);
            }
            _ => bail!("{path}: unsupported schema type {ty}"),
        };
        ensure!(valid, "{path}: expected {ty}");
        Ok(())
    }

    fn array<'a>(&mut self, value: &'a Value, path: &str) -> Result<&'a [Value]> {
        let values = value
            .as_array()
            .with_context(|| format!("{path}: expected array"))?;
        self.count(values.len(), path)?;
        Ok(values)
    }

    fn count(&mut self, count: usize, path: &str) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(count)
            .with_context(|| format!("{path}: record exceeds {JSON_MAX_VALUES} values"))?;
        Ok(())
    }
}

fn int_list_type(ty: &str) -> Option<(&str, u8)> {
    let inner = ty.strip_prefix("vec:list_")?;
    let width = match inner {
        "byte" | "ubyte" | "int8" | "uint8" => 1,
        "short" | "ushort" | "int16" | "uint16" => 2,
        "int" | "uint" | "int32" | "uint32" | "enum" => 4,
        "long" | "ulong" | "int64" | "uint64" => 8,
        _ => return None,
    };
    Some((inner, width))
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

fn elem_stride(kind: Kind) -> Option<usize> {
    Some(match kind {
        Kind::VecStr | Kind::VecTable => 4,
        Kind::VecBool => 1,
        Kind::VecF32 => 4,
        Kind::VecF64 => 8,
        Kind::VecInt(width) => width as usize,
        _ => return None,
    })
}
