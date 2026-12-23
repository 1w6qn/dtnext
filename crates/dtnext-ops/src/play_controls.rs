pub mod building {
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
}

pub mod squad {
    use serde::Deserialize;
    use serde_json::Value;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct EditSquad {
        pub slots: Vec<Option<Slot>>,
        /// Paired, optional fields keep older management clients compatible. The
        /// desktop always supplies both, and will not silently downgrade on failure.
        #[serde(default, rename = "operationId")]
        pub operation_id: Option<String>,
        #[serde(default, rename = "packageHash")]
        pub package_hash: Option<String>,
        #[serde(default, rename = "expectedMemberIds")]
        pub expected_member_ids: Option<Vec<Option<i32>>>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct Slot {
        pub char_inst_id: i32,
    }

    pub enum EditError {
        Invalid,
        Missing,
        Conflict,
        Unavailable,
    }

    pub type EditResult = Result<Value, EditError>;
}

pub mod building_room {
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
}

pub mod stronghold {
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
}
