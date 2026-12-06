//! Narrow local-operator base mutation commands; no raw save editing.
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EditRoom {
    pub slot: String,
    pub expected_state: i64,
    pub expected_level: i64,
    pub expected_room: String,
    pub action: RoomAction,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum RoomAction {
    Clean,
    Build { room: String },
    Upgrade,
    Finish,
    Downgrade,
    Demolish,
}

#[derive(Debug)]
pub enum EditError {
    Missing,
    Invalid,
    Conflict,
    Rejected,
    Unavailable,
}

pub type EditResult = Result<Value, EditError>;
