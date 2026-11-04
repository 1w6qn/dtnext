//! 请求体解析运行时：contract-gen 生成的 `request` 模块只声明字段与别名，
//! 具体的 JSON 取值/类型校验/缺省语义统一在这里实现，避免每个端点手写一遍。
//!
//! 语义（与旧的手写解析器保持兼容，见 crates/dtnext-net/tests 的 400 用例）：
//! - `Lenient`：任何输入都不报错，非对象/非法 JSON 一律按"字段全缺省"处理（login）；
//! - `NullableObject`：空体 / 空白 / `null` → 缺省；非法 JSON → 错误；合法 JSON 必须是对象（settle）；
//! - `OptionalObject`：空体 / 空白 / `null` → 缺省；非法 JSON → 错误；合法 JSON 必须是对象（batchChangeWorkChar）；
//! - `StrictObject`：必须有对象体；空体 / `null` / 非对象 → 错误（assignChar、useItem）。

use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyMode {
    Lenient,
    NullableObject,
    OptionalObject,
    StrictObject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyError {
    /// 不是 JSON 或不是 JSON 对象。
    Malformed,
    /// 必填字段缺失（或为 null）。
    MissingField(&'static str),
    /// 字段存在但类型不对。
    FieldType(&'static str),
}

impl std::fmt::Display for BodyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BodyError::Malformed => write!(f, "malformed JSON body"),
            BodyError::MissingField(name) => write!(f, "missing field {name}"),
            BodyError::FieldType(name) => write!(f, "field {name} has the wrong type"),
        }
    }
}

impl std::error::Error for BodyError {}

/// 解析后的请求体；`object` 为 `None` 表示"缺省对象"（空体/null，各字段都取默认值）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Body {
    object: Option<Map<String, Value>>,
}

impl Body {
    /// 按端点的 body mode 解析请求体。
    pub fn parse(bytes: &[u8], mode: BodyMode) -> Result<Self, BodyError> {
        let text = std::str::from_utf8(bytes).map_err(|_| BodyError::Malformed)?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return match mode {
                BodyMode::StrictObject => Err(BodyError::Malformed),
                _ => Ok(Self::default()),
            };
        }
        let value: Value = match serde_json::from_str(trimmed) {
            Ok(value) => value,
            Err(_) => {
                if mode == BodyMode::Lenient {
                    return Ok(Self::default());
                }
                return Err(BodyError::Malformed);
            }
        };
        if value.is_null() {
            return match mode {
                BodyMode::StrictObject => Err(BodyError::Malformed),
                _ => Ok(Self::default()),
            };
        }
        match value {
            Value::Object(map) => Ok(Self { object: Some(map) }),
            _ => {
                if mode == BodyMode::Lenient {
                    Ok(Self::default())
                } else {
                    Err(BodyError::Malformed)
                }
            }
        }
    }

    /// 按别名顺序取第一个存在的字段（`null` 视为缺省）。
    fn lookup(&self, aliases: &[&'static str]) -> Option<&'_ Value> {
        let object = self.object.as_ref()?;
        aliases.iter().find_map(|name| match object.get(*name) {
            None | Some(Value::Null) => None,
            Some(value) => Some(value),
        })
    }

    fn field(aliases: &[&'static str]) -> &'static str {
        aliases.first().copied().unwrap_or("?")
    }

    /// 可选字符串字段：缺失/null → None，非字符串 → 类型错误。
    pub fn string(&self, aliases: &[&'static str]) -> Result<Option<String>, BodyError> {
        match self.lookup(aliases) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(BodyError::FieldType(Self::field(aliases))),
        }
    }

    /// 必填字符串字段。
    pub fn required_string(&self, aliases: &[&'static str]) -> Result<String, BodyError> {
        match self.lookup(aliases) {
            None => Err(BodyError::MissingField(Self::field(aliases))),
            Some(Value::String(text)) => Ok(text.clone()),
            Some(_) => Err(BodyError::FieldType(Self::field(aliases))),
        }
    }

    /// 可选"字符串或数字"字段（客户端旧版本会把 id 发成数字）。
    pub fn string_or_number(&self, aliases: &[&'static str]) -> Result<Option<String>, BodyError> {
        match self.lookup(aliases) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(Value::Number(number)) => Ok(Some(number.to_string())),
            Some(_) => Err(BodyError::FieldType(Self::field(aliases))),
        }
    }

    /// 可选整数字段（数字或数字字符串）。
    pub fn i64(&self, aliases: &[&'static str]) -> Result<Option<i64>, BodyError> {
        match self.lookup(aliases) {
            None => Ok(None),
            Some(value) => Ok(Some(parse_i64(value).ok_or_else(|| {
                BodyError::FieldType(Self::field(aliases))
            })?)),
        }
    }

    /// 必填整数字段。
    pub fn required_i64(&self, aliases: &[&'static str]) -> Result<i64, BodyError> {
        match self.i64(aliases)? {
            Some(value) => Ok(value),
            None => Err(BodyError::MissingField(Self::field(aliases))),
        }
    }

    /// 可选整数数组（元素可为数字或数字字符串）。
    pub fn i64_list(&self, aliases: &[&'static str]) -> Result<Option<Vec<i64>>, BodyError> {
        match self.lookup(aliases) {
            None => Ok(None),
            Some(Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(parse_i64(item).ok_or_else(|| {
                        BodyError::FieldType(Self::field(aliases))
                    })?);
                }
                Ok(Some(out))
            }
            Some(_) => Err(BodyError::FieldType(Self::field(aliases))),
        }
    }

    /// 必填整数数组。
    pub fn required_i64_list(&self, aliases: &[&'static str]) -> Result<Vec<i64>, BodyError> {
        match self.i64_list(aliases)? {
            Some(value) => Ok(value),
            None => Err(BodyError::MissingField(Self::field(aliases))),
        }
    }

    /// 必填字符串数组。
    pub fn required_string_list(&self, aliases: &[&'static str]) -> Result<Vec<String>, BodyError> {
        match self.string_list(aliases)? {
            Some(value) => Ok(value),
            None => Err(BodyError::MissingField(Self::field(aliases))),
        }
    }
    /// 可选字符串数组（非字符串元素 → 类型错误）。
    pub fn string_list(&self, aliases: &[&'static str]) -> Result<Option<Vec<String>>, BodyError> {
        match self.lookup(aliases) {
            None => Ok(None),
            Some(Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        Value::String(text) => out.push(text.clone()),
                        _ => return Err(BodyError::FieldType(Self::field(aliases))),
                    }
                }
                Ok(Some(out))
            }
            Some(_) => Err(BodyError::FieldType(Self::field(aliases))),
        }
    }
}

fn parse_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lenient_never_fails_and_defaults_on_garbage() {
        let body = Body::parse(b"not json", BodyMode::Lenient).expect("lenient");
        assert_eq!(body.string(&["token"]).unwrap(), None);
        let body = Body::parse(b"[1,2]", BodyMode::Lenient).expect("lenient array");
        assert_eq!(body.string(&["token"]).unwrap(), None);
    }

    #[test]
    fn nullable_and_optional_accept_empty_but_reject_non_object() {
        for mode in [BodyMode::NullableObject, BodyMode::OptionalObject] {
            assert!(Body::parse(b"", mode).is_ok());
            assert!(Body::parse(b"   ", mode).is_ok());
            assert!(Body::parse(b"null", mode).is_ok());
            assert_eq!(Body::parse(b"[]", mode), Err(BodyError::Malformed));
            assert_eq!(Body::parse(b"1", mode), Err(BodyError::Malformed));
            assert_eq!(Body::parse(b"not json", mode), Err(BodyError::Malformed));
        }
    }

    #[test]
    fn strict_object_requires_an_object_body() {
        assert_eq!(Body::parse(b"", BodyMode::StrictObject), Err(BodyError::Malformed));
        assert_eq!(Body::parse(b"null", BodyMode::StrictObject), Err(BodyError::Malformed));
        assert!(Body::parse(b"{}", BodyMode::StrictObject).is_ok());
    }

    #[test]
    fn field_aliases_use_the_first_present_name() {
        let body = Body::parse(br#"{"slotId":"slot_3","charInstIds":[1,"2"]}"#, BodyMode::StrictObject)
            .expect("parse");
        assert_eq!(
            body.string(&["roomSlotId", "slotId"]).unwrap(),
            Some("slot_3".to_string())
        );
        assert_eq!(
            body.i64_list(&["charInstIdList", "charInstIds", "list"]).unwrap(),
            Some(vec![1, 2])
        );
    }

    #[test]
    fn null_fields_are_treated_as_missing() {
        let body = Body::parse(br#"{"roomSlotId":null,"charInstIdList":null}"#, BodyMode::OptionalObject)
            .expect("parse");
        assert_eq!(body.string(&["roomSlotId"]).unwrap(), None);
        assert_eq!(body.i64_list(&["charInstIdList"]).unwrap(), None);
    }

    #[test]
    fn required_fields_report_missing_and_wrong_types() {
        let body = Body::parse(br#"{"roomSlotId":5}"#, BodyMode::StrictObject).expect("parse");
        assert_eq!(body.required_string(&["roomSlotId"]), Err(BodyError::FieldType("roomSlotId")));
        let empty = Body::parse(b"{}", BodyMode::StrictObject).expect("parse");
        assert_eq!(
            empty.required_string(&["roomSlotId"]),
            Err(BodyError::MissingField("roomSlotId"))
        );
        assert_eq!(
            empty.required_i64_list(&["charInstIdList"]),
            Err(BodyError::MissingField("charInstIdList"))
        );
    }

    #[test]
    fn numbers_and_strings_are_accepted_where_the_client_uses_both() {
        let body = Body::parse(br#"{"instId":123,"cnt":"7","list":["a","b"]}"#, BodyMode::StrictObject)
            .expect("parse");
        assert_eq!(body.string_or_number(&["instId"]).unwrap(), Some("123".to_string()));
        assert_eq!(body.i64(&["cnt", "count"]).unwrap(), Some(7));
        assert_eq!(
            body.string_list(&["list"]).unwrap(),
            Some(vec!["a".to_string(), "b".to_string()])
        );
    }

    #[test]
    fn list_elements_must_match_the_declared_type() {
        let body = Body::parse(br#"{"ids":[1,"x"]}"#, BodyMode::StrictObject).expect("parse");
        assert_eq!(body.i64_list(&["ids"]), Err(BodyError::FieldType("ids")));
        let body = Body::parse(br#"{"ids":["a",2]}"#, BodyMode::StrictObject).expect("parse");
        assert_eq!(body.string_list(&["ids"]), Err(BodyError::FieldType("ids")));
        let body = Body::parse(br#"{"ids":"nope"}"#, BodyMode::StrictObject).expect("parse");
        assert_eq!(body.i64_list(&["ids"]), Err(BodyError::FieldType("ids")));
    }
}
