use serde::{Deserialize, Serialize};

pub const MAX_ROOMS: usize = 50;

pub fn valid_key(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Close {
    pub revision: u64,
    pub scene_id: String,
    pub reason: String,
    #[serde(default)]
    pub allow_active: bool,
}

impl Close {
    pub fn valid(&self) -> bool {
        let reason = self.reason.trim();
        valid_key(&self.scene_id)
            && !reason.is_empty()
            && reason.len() <= 240
            && !self.reason.chars().any(char::is_control)
    }
}

pub enum Command {
    List {
        after: Option<String>,
        limit: usize,
    },
    Room(String),
    Player(String),
    Close {
        id: String,
        edit: Close,
        request_id: String,
    },
}

#[derive(Debug)]
pub enum Error {
    Missing,
    StaleRevision,
    Active,
    Invalid,
    Unavailable,
}

pub type Result = std::result::Result<serde_json::Value, Error>;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveEdit {
    pub activity: String,
    pub version: String,
    pub field: String,
    pub expected: i64,
    pub value: i64,
    #[serde(default)]
    pub round_revision: Option<String>,
    pub action: Option<serde_json::Value>,
    pub candidate: Option<String>,
}

impl SaveEdit {
    pub fn edits_round(&self) -> bool {
        matches!(self.field.as_str(), "roundCoin" | "roundHp" | "roundSwap" | "roundAction")
    }
}

#[derive(Debug)]
pub enum SaveError {
    Missing,
    Stale,
    Busy,
    Invalid,
    Rejected(String),
    Unavailable,
}

pub type SaveResult = std::result::Result<serde_json::Value, SaveError>;
