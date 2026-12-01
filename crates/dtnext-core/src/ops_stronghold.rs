//! Narrow control-plane contract for cooperative Stronghold rooms.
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundary_rejects_path_tokens_and_empty_or_multiline_reason() {
        assert!(valid_key("team-123_A"));
        assert!(!valid_key("../team-123"));
        assert!(!valid_key("x%2f"));
        for reason in ["", " ", "line\nnew"] {
            assert!(
                !Close {
                    revision: 1,
                    scene_id: "ac-room-1".into(),
                    reason: reason.into(),
                    allow_active: false
                }
                .valid()
            );
        }
        assert!(
            Close {
                revision: 1,
                scene_id: "ac-room-1".into(),
                reason: "清理卡房".into(),
                allow_active: true
            }
            .valid()
        );
    }
}
