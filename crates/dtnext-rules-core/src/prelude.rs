pub use crate::{reward::RewardBundle, stage::rank_passed, RuleError, RuleOptionExt, RuleResult};
pub use dtnext_data::{Package, Record};
pub use dtnext_json::integer as json_integer;
pub use dtnext_state::PlayerState;
pub use serde_json::{json, Map, Value};

#[macro_export]
macro_rules! some_or {
    ($value:expr, $fallback:expr $(,)?) => {
        match $value {
            Some(value) => value,
            None => $fallback,
        }
    };
}

pub use crate::some_or;

pub trait RequiredField<'a> {
    fn require_i64(&self, name: &str) -> RuleResult<i64>;
    fn require_enum_value(&self, name: &str) -> RuleResult<i64>;
    fn require_bool(&self, name: &str) -> RuleResult<bool>;
    fn require_f32(&self, name: &str) -> RuleResult<f32>;
    fn require_str(&self, name: &str) -> RuleResult<&'a str>;
    fn require_enum(&self, name: &str, enumeration: &str) -> RuleResult<&'a str>;
}

fn field_error(row: &Record<'_>, name: &str, expected: &str) -> RuleError {
    let actual = row.class().field(name).map_or("未声明", |field| field.ty.as_str());
    RuleError::internal(format!(
        "内容包字段 {}.{name} 无法按 {expected} 读取（{actual}）", row.class_name()
    ))
}

impl<'a> RequiredField<'a> for Record<'a> {
    fn require_i64(&self, name: &str) -> RuleResult<i64> {
        self.int_value(name).ok_or_else(|| field_error(self, name, "整数"))
    }

    fn require_enum_value(&self, name: &str) -> RuleResult<i64> {
        self.enum_value(name).ok_or_else(|| field_error(self, name, "枚举"))
    }

    fn require_bool(&self, name: &str) -> RuleResult<bool> {
        self.bool(name).ok_or_else(|| field_error(self, name, "布尔值"))
    }

    fn require_f32(&self, name: &str) -> RuleResult<f32> {
        self.f32(name).ok_or_else(|| field_error(self, name, "float"))
    }

    fn require_str(&self, name: &str) -> RuleResult<&'a str> {
        self.str(name).ok_or_else(|| field_error(self, name, "字符串"))
    }

    fn require_enum(&self, name: &str, enumeration: &str) -> RuleResult<&'a str> {
        self.enum_name(name, enumeration).ok_or_else(|| field_error(self, name, enumeration))
    }
}

pub trait JsonFields {
    fn field(&self, key: &str) -> Option<&Value>;

    fn field_str(&self, key: &str) -> Option<&str> {
        self.field(key)?.as_str()
    }

    fn field_i64(&self, key: &str) -> Option<i64> {
        self.field(key)?.as_i64()
    }

    fn field_bool(&self, key: &str) -> Option<bool> {
        self.field(key)?.as_bool()
    }

    fn field_array(&self, key: &str) -> Option<&Vec<Value>> {
        self.field(key)?.as_array()
    }

    fn field_object(&self, key: &str) -> Option<&Map<String, Value>> {
        self.field(key)?.as_object()
    }
}

impl JsonFields for Value {
    fn field(&self, key: &str) -> Option<&Value> {
        self.get(key)
    }
}

impl JsonFields for Map<String, Value> {
    fn field(&self, key: &str) -> Option<&Value> {
        self.get(key)
    }
}

pub trait JsonValueExt {
    fn i64_or_zero(&self) -> i64;
    fn str_or_empty(&self) -> &str;
    fn array_items(&self) -> std::slice::Iter<'_, Value>;
    fn object_entries(&self) -> impl DoubleEndedIterator<Item = (&String, &Value)>;
    fn object_values(&self) -> impl DoubleEndedIterator<Item = &Value>;
}

impl JsonValueExt for Value {
    fn i64_or_zero(&self) -> i64 {
        self.as_i64().unwrap_or_default()
    }

    fn str_or_empty(&self) -> &str {
        self.as_str().unwrap_or_default()
    }

    fn array_items(&self) -> std::slice::Iter<'_, Value> {
        self.as_array().map(Vec::as_slice).unwrap_or_default().iter()
    }

    fn object_entries(&self) -> impl DoubleEndedIterator<Item = (&String, &Value)> {
        self.as_object().into_iter().flatten()
    }

    fn object_values(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.as_object().into_iter().flat_map(Map::values)
    }
}
