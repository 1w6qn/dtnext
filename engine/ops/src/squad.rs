use serde::Deserialize;
use serde_json::Value;

pub const SQUAD_SLOTS: usize = 12;

pub(crate) fn member_id(slot: &Value) -> Option<u64> {
    slot["charInstId"]
        .as_u64()
        .filter(|id| (1..=i32::MAX as u64).contains(id))
}

pub fn valid_members(slots: &[Value]) -> bool {
    slots.iter().all(|slot| slot.is_null() || member_id(slot).is_some())
}

pub fn readable_slots(slots: &Value) -> bool {
    slots.as_array().is_some_and(|slots| slots.len() <= SQUAD_SLOTS && valid_members(slots))
}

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
