//! FlatBuffers 只读记录访问：schema + 字节 + 表位置 → 按字段名取值。
//!
//! 不复制、不分配（字符串直接借用 mmap 里的 UTF-8）；所有越界都返回 None，
//! 坏数据不会 panic（内容包由自家工具生成，但仍按不可信字节处理）。

use crate::schema::{ClassDef, Kind, Schema, SchemaField};

#[derive(Clone, Copy)]
pub struct Record<'a> {
    buf: &'a [u8],
    pos: usize,
    class: &'a ClassDef,
    schema: &'a Schema,
}

impl fmt::Debug for Record<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Record")
            .field("class", &self.class.name)
            .field("pos", &self.pos)
            .finish()
    }
}

use std::fmt;

impl<'a> Record<'a> {
    pub fn new(
        buf: &'a [u8],
        pos: usize,
        class: &'a ClassDef,
        schema: &'a Schema,
    ) -> Option<Self> {
        // 表头 4 字节 soffset 必须能指向一个合法 vtable
        if pos + 4 > buf.len() {
            return None;
        }
        let rec = Self {
            buf,
            pos,
            class,
            schema,
        };
        let _ = field_count(buf, pos)?;
        Some(rec)
    }

    pub fn class_name(&self) -> &'a str {
        &self.class.name
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn has(&self, name: &str) -> bool {
        self.field_pos(name).is_some()
    }

    fn field_pos(&self, name: &str) -> Option<(usize, &'a SchemaField)> {
        let field = self.class.field(name)?;
        let pos = field_pos(self.buf, self.pos, field.slot)?;
        Some((pos, field))
    }

    pub fn str(&self, name: &str) -> Option<&'a str> {
        let (pos, field) = self.field_pos(name)?;
        if field.kind != Kind::Str {
            return None;
        }
        read_str(self.buf, pos)
    }

    pub fn i64(&self, name: &str) -> Option<i64> {
        let (pos, field) = self.field_pos(name)?;
        match field.kind {
            Kind::Int(width) => read_int(self.buf, pos, width),
            _ => None,
        }
    }

    pub fn f32(&self, name: &str) -> Option<f32> {
        let (pos, field) = self.field_pos(name)?;
        match field.kind {
            Kind::F32 => Some(f32::from_le_bytes(
                self.buf.get(pos..pos + 4)?.try_into().ok()?,
            )),
            _ => None,
        }
    }

    pub fn bool(&self, name: &str) -> Option<bool> {
        let (pos, field) = self.field_pos(name)?;
        if field.kind != Kind::Bool {
            return None;
        }
        self.buf.get(pos).map(|b| *b != 0)
    }

    pub fn table(&self, name: &str) -> Option<Record<'a>> {
        let (pos, field) = self.field_pos(name)?;
        if field.kind != Kind::Table {
            return None;
        }
        let class_name = field.class.as_deref()?;
        let class = self.schema.class(class_name)?;
        let child = read_table(self.buf, pos)?;
        Record::new(self.buf, child, class, self.schema)
    }

    pub fn list(&self, name: &str) -> Option<List<'a>> {
        let (pos, field) = self.field_pos(name)?;
        let class = match field.kind {
            Kind::VecTable => {
                let class_name = field.class.as_deref()?;
                Some(self.schema.class(class_name)?)
            }
            Kind::VecStr | Kind::VecF32 | Kind::VecBool | Kind::VecInt(_) => None,
            _ => return None,
        };
        List::new(self.buf, pos, field.kind, class, self.schema)
    }
}

/// FlatBuffers 向量（只读视图）。
#[derive(Clone, Copy)]
pub struct List<'a> {
    buf: &'a [u8],
    start: usize,
    len: usize,
    kind: Kind,
    class: Option<&'a ClassDef>,
    schema: &'a Schema,
}

impl<'a> List<'a> {
    fn new(
        buf: &'a [u8],
        pos: usize,
        kind: Kind,
        class: Option<&'a ClassDef>,
        schema: &'a Schema,
    ) -> Option<Self> {
        let (len, start) = read_vec(buf, pos)?;
        let stride = elem_stride(kind)?;
        if start.checked_add(len.checked_mul(stride)?)? > buf.len() {
            return None;
        }
        Some(Self {
            buf,
            start,
            len,
            kind,
            class,
            schema,
        })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn elem_pos(&self, i: usize) -> Option<usize> {
        if i >= self.len {
            return None;
        }
        Some(self.start + i * elem_stride(self.kind)?)
    }

    pub fn str(&self, i: usize) -> Option<&'a str> {
        if self.kind != Kind::VecStr {
            return None;
        }
        read_str(self.buf, self.elem_pos(i)?)
    }

    pub fn i64(&self, i: usize) -> Option<i64> {
        match self.kind {
            Kind::VecInt(width) => read_int(self.buf, self.elem_pos(i)?, width),
            _ => None,
        }
    }

    pub fn f32(&self, i: usize) -> Option<f32> {
        if self.kind != Kind::VecF32 {
            return None;
        }
        Some(f32::from_le_bytes(
            self.buf
                .get(self.elem_pos(i)?..self.elem_pos(i)? + 4)?
                .try_into()
                .ok()?,
        ))
    }

    pub fn bool(&self, i: usize) -> Option<bool> {
        if self.kind != Kind::VecBool {
            return None;
        }
        self.buf.get(self.elem_pos(i)?).map(|b| *b != 0)
    }

    pub fn table(&self, i: usize) -> Option<Record<'a>> {
        if self.kind != Kind::VecTable {
            return None;
        }
        let class = self.class?;
        let child = read_table(self.buf, self.elem_pos(i)?)?;
        Record::new(self.buf, child, class, self.schema)
    }
}

fn elem_stride(kind: Kind) -> Option<usize> {
    Some(match kind {
        Kind::VecStr | Kind::VecTable => 4,
        Kind::VecBool => 1,
        Kind::VecF32 => 4,
        Kind::VecInt(width) => width as usize,
        _ => return None,
    })
}

fn u16le(buf: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(buf.get(off..off + 2)?.try_into().ok()?))
}

fn u32le(buf: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(buf.get(off..off + 4)?.try_into().ok()?))
}

pub(crate) fn field_count(buf: &[u8], pos: usize) -> Option<usize> {
    let soff = u32le(buf, pos)? as i32;
    if soff == 0 {
        return None;
    }
    let vt = (pos as i64 - soff as i64) as usize;
    let size = u16le(buf, vt)? as usize;
    Some(size)
}

/// vtable 语义：slot 是 vtable 字节偏移，返回字段值的绝对位置。
pub(crate) fn field_pos(buf: &[u8], pos: usize, slot: usize) -> Option<usize> {
    let soff = u32le(buf, pos)? as i32;
    if soff == 0 {
        return None;
    }
    let vt = (pos as i64 - soff as i64) as usize;
    let vtable_size = u16le(buf, vt)? as usize;
    if vtable_size < 4 || slot + 2 > vtable_size {
        return None;
    }
    let entry = u16le(buf, vt + slot)? as usize;
    if entry == 0 {
        return None;
    }
    Some(pos + entry)
}

pub(crate) fn read_str(buf: &[u8], off: usize) -> Option<&str> {
    let str_pos = off.checked_add(u32le(buf, off)? as usize)?;
    let len = u32le(buf, str_pos)? as usize;
    let start = str_pos.checked_add(4)?;
    std::str::from_utf8(buf.get(start..start + len)?).ok()
}

pub(crate) fn read_table(buf: &[u8], off: usize) -> Option<usize> {
    off.checked_add(u32le(buf, off)? as usize)
}

pub(crate) fn read_vec(buf: &[u8], off: usize) -> Option<(usize, usize)> {
    let vec_pos = off.checked_add(u32le(buf, off)? as usize)?;
    let len = u32le(buf, vec_pos)? as usize;
    Some((len, vec_pos + 4))
}

pub(crate) fn read_int(buf: &[u8], off: usize, width: u8) -> Option<i64> {
    Some(match width {
        1 => *buf.get(off)? as i8 as i64,
        2 => i16::from_le_bytes(buf.get(off..off + 2)?.try_into().ok()?) as i64,
        4 => u32le(buf, off)? as i32 as i64,
        8 => i64::from_le_bytes(buf.get(off..off + 8)?.try_into().ok()?),
        _ => return None,
    })
}
