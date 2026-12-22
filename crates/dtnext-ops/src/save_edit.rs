use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub value: Value,
    pub expected: String,
    pub apply: bool,
}

#[derive(Debug)]
pub enum EditError {
    Invalid(String),
    Missing,
    Conflict,
    Storage,
}

pub type EditResult = Result<Value, EditError>;
