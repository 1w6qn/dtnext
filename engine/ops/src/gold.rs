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

/// Authorization routes are excluded before diagnostic traffic is retained.
pub fn is_credential_path(target: &str) -> bool {
    let path = target
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    path.ends_with("/lua-console-grant") || path.ends_with("/lua-console-gold")
}
