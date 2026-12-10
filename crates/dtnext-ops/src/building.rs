/// Single-player facility advance on the authenticated management plane.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FastForward {
    pub delta_time: i64,
    /// Omit to preview and get the current sequence. Reusing it cannot advance twice.
    pub expected_serial: Option<i64>,
}

pub const MAX_DELTA_TIME: i64 = 24 * 3600;

pub enum FastForwardError {
    Invalid,
    Missing,
    Conflict,
    Unavailable,
}

pub type FastForwardResult = Result<serde_json::Value, FastForwardError>;
