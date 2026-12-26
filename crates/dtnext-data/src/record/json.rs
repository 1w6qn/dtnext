use serde_json::{Map, Value};

use super::{List, Record, JSON_MAX_DEPTH, JSON_MAX_VALUES};
use crate::schema::{FieldType, Kind, SchemaField};

/// 业务层只负责需要领域知识的记录和枚举替换。
pub trait JsonProjection {
    fn record(&self, row: Record<'_>) -> Option<Value>;
    fn integer(&self, row: Record<'_>, field: &str, value: i64) -> Value;
}

#[derive(Clone, Copy)]
pub enum JsonFormat<'a> {
    /// 小驼峰字段，缺失向量为空，字典同键以后者为准。
    Default,
    /// 小驼峰字段，区分未写入与空向量，拒绝坏行、未知类型和重复键。
    Strict,
    /// 保留 schema 字段名，字典只收字符串键，跳过无法读取的行。
    Projection(&'a dyn JsonProjection),
}

impl<'a> JsonFormat<'a> {
    pub fn record(self, row: Record<'_>) -> Option<Value> {
        self.reader().record(row, 0)
    }

    pub fn field(self, row: Record<'_>, name: &str) -> Option<Value> {
        self.reader().field(row, row.class().field(name)?, 0)
    }

    fn reader(self) -> Reader<'a> {
        Reader {
            format: self,
            remaining: match self {
                Self::Default => JSON_MAX_VALUES,
                _ => usize::MAX,
            },
        }
    }
}

struct Reader<'a> {
    format: JsonFormat<'a>,
    remaining: usize,
}

impl Reader<'_> {
    fn record(&mut self, row: Record<'_>, depth: usize) -> Option<Value> {
        match self.format {
            JsonFormat::Default if depth >= JSON_MAX_DEPTH => return None,
            JsonFormat::Strict if depth > 64 => return None,
            JsonFormat::Projection(_) if depth > 32 => return Some(Value::Null),
            JsonFormat::Projection(projection) => {
                if let Some(value) = projection.record(row) {
                    return Some(value);
                }
            }
            _ => {}
        }
        self.remaining = self.remaining.checked_sub(1)?;
        let mut object = Map::new();
        for field in &row.class().fields {
            let mut name = field.name.clone();
            if !matches!(self.format, JsonFormat::Projection(_)) {
                if let Some(first) = name.get_mut(..1) {
                    first.make_ascii_lowercase();
                }
            }
            object.insert(name, self.field(row, field, depth + 1)?);
        }
        Some(Value::Object(object))
    }

    fn field(&mut self, row: Record<'_>, field: &SchemaField, depth: usize) -> Option<Value> {
        let strict = matches!(self.format, JsonFormat::Strict);
        if strict && depth > 64 {
            return None;
        }
        let name = field.name.as_str();
        let child_depth = depth + usize::from(strict);
        Some(match field.kind {
            FieldType::Scalar(Kind::Str) => Value::from(row.str(name)),
            FieldType::Scalar(Kind::Bool) => Value::from(row.bool(name).unwrap_or_default()),
            FieldType::Scalar(Kind::Int(_)) => {
                let value = row.i64_or_zero(name);
                match self.format {
                    JsonFormat::Projection(projection) => projection.integer(row, name, value),
                    _ => Value::from(value),
                }
            }
            FieldType::Scalar(Kind::F32) => Value::from(row.f32(name).unwrap_or_default()),
            FieldType::Scalar(Kind::F64) => Value::from(row.f64(name).unwrap_or_default()),
            FieldType::Scalar(Kind::Table) => match row.table(name) {
                Some(child) => self.record(child, child_depth)?,
                None if strict && row.has(name) => return None,
                None => Value::Null,
            },
            FieldType::Scalar(Kind::Unknown) if strict => return None,
            FieldType::Scalar(Kind::Unknown) => Value::Null,
            FieldType::List(_) => {
                let dictionary = field.is_dictionary();
                let Some(list) = row.list(name) else {
                    if strict && row.has(name) {
                        return None;
                    }
                    return Some(if dictionary {
                        Value::Object(Map::new())
                    } else if strict {
                        Value::Null
                    } else {
                        Value::Array(Vec::new())
                    });
                };
                if dictionary {
                    self.dictionary(list, depth)?
                } else {
                    self.array(list, child_depth)?
                }
            }
            FieldType::NestedList(_) => {
                if !row.has(name) {
                    return Some(if strict {
                        Value::Null
                    } else {
                        Value::Array(Vec::new())
                    });
                }
                let groups = row.nested_lists(name)?;
                self.remaining = self.remaining.checked_sub(groups.len())?;
                Value::Array(
                    groups
                        .into_iter()
                        .map(|group| self.array(group, child_depth))
                        .collect::<Option<_>>()?,
                )
            }
        })
    }

    fn dictionary(&mut self, list: List<'_>, depth: usize) -> Option<Value> {
        self.remaining = self.remaining.checked_sub(list.len())?;
        let mut values = Map::new();
        for i in 0..list.len() {
            let (row, key, field) = match self.format {
                JsonFormat::Projection(_) => {
                    let Some(row) = list.table(i) else { continue };
                    let Some(key) = row.str("Key") else { continue };
                    let Some(field) = row.class().field("Value") else {
                        continue;
                    };
                    if depth > 32 {
                        continue;
                    }
                    (row, key.to_owned(), field)
                }
                JsonFormat::Default | JsonFormat::Strict => {
                    let row = list.table(i)?;
                    let key = match row.str("Key") {
                        Some(key) => key.to_owned(),
                        None if matches!(self.format, JsonFormat::Default)
                            || row.class().field("Key")?.kind.is_integer() =>
                        {
                            row.i64_or_zero("Key").to_string()
                        }
                        None => return None,
                    };
                    (row, key, row.class().field("Value")?)
                }
            };
            let value = self.field(row, field, depth + 1)?;
            if values.insert(key, value).is_some() && matches!(self.format, JsonFormat::Strict) {
                return None;
            }
        }
        Some(Value::Object(values))
    }

    fn array(&mut self, list: List<'_>, depth: usize) -> Option<Value> {
        self.remaining = self.remaining.checked_sub(list.len())?;
        let mut rows = Vec::with_capacity(list.len());
        for i in 0..list.len() {
            let value = match list.kind {
                Kind::Table => list.table(i).and_then(|row| self.record(row, depth)),
                Kind::Str => list.str(i).map(Value::from),
                Kind::Bool => list.bool(i).map(Value::from),
                Kind::Int(_) => list.i64(i).map(Value::from),
                Kind::F32 => list.f32(i).map(Value::from),
                Kind::F64 => list.f64(i).map(Value::from),
                Kind::Unknown => None,
            };
            match value {
                Some(value) => rows.push(value),
                None if matches!(self.format, JsonFormat::Projection(_)) => continue,
                None => return None,
            }
        }
        Some(Value::Array(rows))
    }
}
