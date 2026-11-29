use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoldEdit {
    pub gold: i64,
    pub expected: Option<i64>,
}

pub enum GoldError {
    Invalid,
    Missing,
    Conflict,
    Storage,
}

pub type GoldResult = Result<serde_json::Value, GoldError>;
