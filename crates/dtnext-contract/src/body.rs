use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyMode {
    Lenient,
    NullableObject,
    OptionalObject,
    StrictObject,
    /// 直接按 JSON 对象解码，只接受 JSON 允许的边界空白。
    JsonObject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyError {
    Malformed,
    MissingField(&'static str),
    FieldType(&'static str),
    OutOfRange(&'static str),
    BadLength(&'static str),
}

impl std::fmt::Display for BodyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BodyError::Malformed => write!(f, "malformed JSON body"),
            BodyError::MissingField(name) => write!(f, "missing field {name}"),
            BodyError::FieldType(name) => write!(f, "field {name} has the wrong type"),
            BodyError::OutOfRange(name) => write!(f, "field {name} is out of the allowed range"),
            BodyError::BadLength(name) => write!(f, "field {name} violates the length constraints"),
        }
    }
}

impl std::error::Error for BodyError {}

/// 契约保证请求中的字段别名互不重叠。字符串、字符串列表和 JSON 字段只取一次。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Body {
    object: Option<Map<String, Value>>,
}

impl Body {
    pub fn parse(bytes: &[u8], mode: BodyMode) -> Result<Self, BodyError> {
        if mode == BodyMode::JsonObject {
            let object = dtnext_json::from_slice(bytes).map_err(|_| BodyError::Malformed)?;
            return Ok(Self { object: Some(object) });
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|_| BodyError::Malformed)?
            .trim();
        if text.is_empty() && mode != BodyMode::StrictObject {
            return Ok(Self::default());
        }
        match dtnext_json::from_str(text) {
            Ok(Value::Object(object)) => Ok(Self { object: Some(object) }),
            Ok(Value::Null) if mode != BodyMode::StrictObject => Ok(Self::default()),
            _ if mode == BodyMode::Lenient => Ok(Self::default()),
            _ => Err(BodyError::Malformed),
        }
    }

    fn first_non_null(&self, aliases: &[&'static str]) -> Option<&Value> {
        let object = self.object.as_ref()?;
        aliases.iter().find_map(|name| object.get(*name).filter(|value| !value.is_null()))
    }

    fn take_first_non_null(&mut self, aliases: &[&'static str]) -> Option<Value> {
        let object = self.object.as_mut()?;
        aliases.iter().find_map(|name| {
            object.get_mut(*name).map(Value::take).filter(|value| !value.is_null())
        })
    }

    fn primary_name(aliases: &[&'static str]) -> &'static str {
        aliases.first().copied().unwrap_or("?")
    }

    // 这些字段由领域按活动类型、配置或玩家状态决定何时必需。原始类型不符时留空。
    pub(crate) fn project_string(&mut self, aliases: &[&'static str]) -> Option<String> {
        self.string(aliases).ok().flatten()
    }

    pub(crate) fn project_i64(&self, aliases: &[&'static str]) -> Option<i64> {
        self.first_non_null(aliases)?.as_i64()
    }

    pub(crate) fn project_i64_list(&self, aliases: &[&'static str]) -> Option<Vec<i64>> {
        self.first_non_null(aliases)?.as_array()?.iter().map(Value::as_i64).collect()
    }

    pub(crate) fn project_i64_items(&self, aliases: &[&'static str]) -> Option<Vec<Option<i64>>> {
        let items = self.first_non_null(aliases)?.as_array()?;
        Some(items.iter().map(Value::as_i64).collect())
    }

    pub(crate) fn project_string_items(&mut self, aliases: &[&'static str]) -> Option<Vec<Option<String>>> {
        let Value::Array(items) = self.take_first_non_null(aliases)? else { return None };
        Some(items.into_iter().map(|item| match item {
            Value::String(text) => Some(text),
            _ => None,
        }).collect())
    }

    pub fn string(&mut self, aliases: &[&'static str]) -> Result<Option<String>, BodyError> {
        match self.take_first_non_null(aliases) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(BodyError::FieldType(Self::primary_name(aliases))),
        }
    }

    pub fn required_string(&mut self, aliases: &[&'static str]) -> Result<String, BodyError> {
        self.string(aliases)?.ok_or_else(|| BodyError::MissingField(Self::primary_name(aliases)))
    }

    // 必填可空字段以第一个出现的别名为准，显式 null 也算出现。
    pub fn required_nullable_string(
        &mut self,
        aliases: &[&'static str],
    ) -> Result<Option<String>, BodyError> {
        let value = self.object.as_mut()
            .and_then(|object| aliases.iter().find_map(|name| object.get_mut(*name).map(Value::take)))
            .ok_or_else(|| BodyError::MissingField(Self::primary_name(aliases)))?;
        match value {
            Value::Null => Ok(None),
            Value::String(text) => Ok(Some(text)),
            _ => Err(BodyError::FieldType(Self::primary_name(aliases))),
        }
    }

    /// 可选"字符串或数字"字段（客户端旧版本会把 id 发成数字）。
    pub fn string_or_number(&mut self, aliases: &[&'static str]) -> Result<Option<String>, BodyError> {
        match self.take_first_non_null(aliases) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(Value::Number(number)) => Ok(Some(number.to_string())),
            Some(_) => Err(BodyError::FieldType(Self::primary_name(aliases))),
        }
    }

    /// HGSDK 的平台字段兼容枚举名与有符号整数。
    pub fn string_or_integer(&mut self, aliases: &[&'static str]) -> Result<Option<String>, BodyError> {
        match self.take_first_non_null(aliases) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(value) => value.as_i64().map(|n| Some(n.to_string()))
                .ok_or_else(|| BodyError::FieldType(Self::primary_name(aliases))),
        }
    }

    pub fn required_string_or_integer(&mut self, aliases: &[&'static str]) -> Result<String, BodyError> {
        self.string_or_integer(aliases)?.ok_or_else(|| BodyError::MissingField(Self::primary_name(aliases)))
    }

    /// 可选整数字段（数字或数字字符串）。
    pub fn i64(&self, aliases: &[&'static str]) -> Result<Option<i64>, BodyError> {
        self.first_non_null(aliases)
            .map(|value| parse_i64(value).ok_or_else(|| BodyError::FieldType(Self::primary_name(aliases))))
            .transpose()
    }

    pub fn required_i64(&self, aliases: &[&'static str]) -> Result<i64, BodyError> {
        self.i64(aliases)?.ok_or_else(|| BodyError::MissingField(Self::primary_name(aliases)))
    }

    /// 可选整数数组（元素可为数字或数字字符串）。
    pub fn i64_list(&self, aliases: &[&'static str]) -> Result<Option<Vec<i64>>, BodyError> {
        match self.first_non_null(aliases) {
            None => Ok(None),
            Some(Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(
                        parse_i64(item)
                            .ok_or_else(|| BodyError::FieldType(Self::primary_name(aliases)))?,
                    );
                }
                Ok(Some(out))
            }
            Some(_) => Err(BodyError::FieldType(Self::primary_name(aliases))),
        }
    }

    pub fn required_i64_list(&self, aliases: &[&'static str]) -> Result<Vec<i64>, BodyError> {
        self.i64_list(aliases)?.ok_or_else(|| BodyError::MissingField(Self::primary_name(aliases)))
    }

    pub fn required_string_list(&mut self, aliases: &[&'static str]) -> Result<Vec<String>, BodyError> {
        self.string_list(aliases)?.ok_or_else(|| BodyError::MissingField(Self::primary_name(aliases)))
    }

    pub fn json(&mut self, aliases: &[&'static str]) -> Result<Value, BodyError> {
        Ok(self.take_first_non_null(aliases).unwrap_or(Value::Null))
    }

    pub fn required_json(&mut self, aliases: &[&'static str]) -> Result<Value, BodyError> {
        self.take_first_non_null(aliases)
            .ok_or_else(|| BodyError::MissingField(Self::primary_name(aliases)))
    }

    /// 可选布尔字段（客户端版本差异可能发 0/1）。
    pub fn bool(&self, aliases: &[&'static str]) -> Result<Option<bool>, BodyError> {
        match self.first_non_null(aliases) {
            None => Ok(None),
            Some(Value::Bool(value)) => Ok(Some(*value)),
            Some(Value::Number(number)) => match number.as_i64() {
                Some(1) => Ok(Some(true)),
                Some(0) => Ok(Some(false)),
                _ => Err(BodyError::FieldType(Self::primary_name(aliases))),
            },
            Some(_) => Err(BodyError::FieldType(Self::primary_name(aliases))),
        }
    }

    pub fn required_bool(&self, aliases: &[&'static str]) -> Result<bool, BodyError> {
        self.bool(aliases)?.ok_or_else(|| BodyError::MissingField(Self::primary_name(aliases)))
    }

    pub fn string_list(&mut self, aliases: &[&'static str]) -> Result<Option<Vec<String>>, BodyError> {
        let invalid = || BodyError::FieldType(Self::primary_name(aliases));
        match self.take_first_non_null(aliases) {
            None => Ok(None),
            Some(Value::Array(items)) => items.into_iter().map(|item| match item {
                Value::String(text) => Ok(text),
                _ => Err(invalid()),
            }).collect::<Result<_, _>>().map(Some),
            Some(_) => Err(invalid()),
        }
    }
}

pub fn require_json_shape(
    field: &'static str,
    value: Value,
    matches: fn(&Value) -> bool,
) -> Result<Value, BodyError> {
    if value.is_null() || matches(&value) {
        Ok(value)
    } else {
        Err(BodyError::FieldType(field))
    }
}

pub fn require_i64_in(
    field: &'static str,
    value: i64,
    min: Option<i64>,
    max: Option<i64>,
) -> Result<i64, BodyError> {
    if min.is_some_and(|lower| value < lower) || max.is_some_and(|upper| value > upper) {
        return Err(BodyError::OutOfRange(field));
    }
    Ok(value)
}

pub fn require_i64_in_opt(
    field: &'static str,
    value: Option<i64>,
    min: Option<i64>,
    max: Option<i64>,
) -> Result<Option<i64>, BodyError> {
    value.map(|value| require_i64_in(field, value, min, max)).transpose()
}

pub fn require_string(
    field: &'static str,
    value: String,
    non_empty: bool,
    max_len: Option<usize>,
) -> Result<String, BodyError> {
    let too_long = max_len.is_some_and(|limit| value.chars().count() > limit);
    if (non_empty && value.is_empty()) || too_long {
        return Err(BodyError::BadLength(field));
    }
    Ok(value)
}

pub fn require_string_opt(
    field: &'static str,
    value: Option<String>,
    non_empty: bool,
    max_len: Option<usize>,
) -> Result<Option<String>, BodyError> {
    value.map(|value| require_string(field, value, non_empty, max_len)).transpose()
}

fn parse_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}
