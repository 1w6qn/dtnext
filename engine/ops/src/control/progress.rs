use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Claim {
    /// Current actor revision returned by the dry-run.
    pub expected_revision: u64,
}

#[derive(Debug)]
pub enum Error {
    Unavailable,
    Missing,
    Conflict,
}

pub type Result = std::result::Result<serde_json::Value, Error>;
