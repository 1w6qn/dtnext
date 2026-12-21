pub use crate::{reward::{GrantedItem, RewardBundle}, RuleError, RuleOptionExt, RuleResult};
pub use dtnext_data::{Package, Record};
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
