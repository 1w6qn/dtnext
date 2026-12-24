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
