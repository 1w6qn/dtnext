// 私人宿舍的 owners 和干员的 privateRooms 必须双向一一对应。客户端用 -1 清空归属。

use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

pub const PRIVATE_ROOMS: &str = "PRIVATE";
pub const EMPTY_CHAR_INST: i64 = -1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DormReject {
    UnknownPrivateRoom,
    MissingCharInst,
    InvalidCharInst,
    UnknownCharInst,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SetDormOwnerOutcome {
    pub changed: bool,
    pub reject: Option<DormReject>,
}

fn string_list(value: Option<Value>) -> Vec<String> {
    value
        .and_then(|value| {
            value.as_array().map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn int_list(value: Option<Value>) -> Vec<i64> {
    value
        .and_then(|value| {
            value
                .as_array()
                .map(|items| items.iter().filter_map(Value::as_i64).collect())
        })
        .unwrap_or_default()
}

fn int_values(items: &[i64]) -> Value {
    Value::Array(items.iter().map(|id| Value::from(*id)).collect())
}

fn string_values(items: &[String]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(item.clone()))
            .collect(),
    )
}

pub fn set_private_dorm_owner(
    state: &mut PlayerState,
    slot_id: &str,
    char_inst_id: Option<i64>,
) -> Result<SetDormOwnerOutcome, RuleError> {
    let private = state
        .get(&["building", "rooms", PRIVATE_ROOMS])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    if !private.contains_key(slot_id) {
        tracing::warn!(slot = slot_id, "setPrivateDormOwner: unknown private room");
        return Ok(SetDormOwnerOutcome {
            changed: false,
            reject: Some(DormReject::UnknownPrivateRoom),
        });
    }
    let Some(char_inst_id) = char_inst_id else {
        tracing::warn!(slot = slot_id, "setPrivateDormOwner: missing charInstId");
        return Ok(SetDormOwnerOutcome {
            changed: false,
            reject: Some(DormReject::MissingCharInst),
        });
    };
    if char_inst_id <= 0 && char_inst_id != EMPTY_CHAR_INST {
        return Ok(SetDormOwnerOutcome {
            changed: false,
            reject: Some(DormReject::InvalidCharInst),
        });
    }
    let new_key = char_inst_id.to_string();
    if char_inst_id > 0
        && (state.get(&["troop", "chars", new_key.as_str()]).is_none()
            || state
                .get(&["building", "chars", new_key.as_str()])
                .is_none())
    {
        return Ok(SetDormOwnerOutcome {
            changed: false,
            reject: Some(DormReject::UnknownCharInst),
        });
    }

    let mut changed = false;

    let old_owners = int_list(
        private
            .get(slot_id)
            .and_then(|room| room.get("owners"))
            .cloned(),
    );
    for old_id in old_owners {
        if old_id <= 0 || old_id == char_inst_id {
            continue;
        }
        let key = old_id.to_string();
        let rooms = string_list(state.get(&["building", "chars", key.as_str(), "privateRooms"]));
        if !rooms.iter().any(|room| room == slot_id) {
            continue;
        }
        let next: Vec<String> = rooms.into_iter().filter(|room| room != slot_id).collect();
        if state.set_value(
            &["building", "chars", key.as_str(), "privateRooms"],
            string_values(&next),
        )? {
            changed = true;
        }
    }

    if state
        .get(&["building", "chars", new_key.as_str()])
        .is_some()
    {
        let current =
            string_list(state.get(&["building", "chars", new_key.as_str(), "privateRooms"]));
        for other_slot in &current {
            if other_slot == slot_id {
                continue;
            }
            let mut owners = int_list(state.get(&[
                "building",
                "rooms",
                PRIVATE_ROOMS,
                other_slot.as_str(),
                "owners",
            ]));
            let previous_count = owners.len();
            owners.retain(|id| *id != char_inst_id);
            if owners.len() != previous_count {
                if state.set_value(
                    &[
                        "building",
                        "rooms",
                        PRIVATE_ROOMS,
                        other_slot.as_str(),
                        "owners",
                    ],
                    int_values(&owners),
                )? {
                    changed = true;
                }
            }
        }
        let next = vec![slot_id.to_string()];
        if next != current {
            if state.set_value(
                &["building", "chars", new_key.as_str(), "privateRooms"],
                string_values(&next),
            )? {
                changed = true;
            }
        }
    }

    let next_owners = if char_inst_id == EMPTY_CHAR_INST {
        Vec::new()
    } else {
        vec![char_inst_id]
    };
    let current_owners = int_list(
        private
            .get(slot_id)
            .and_then(|room| room.get("owners"))
            .cloned(),
    );
    if current_owners != next_owners {
        if state.set_value(
            &["building", "rooms", PRIVATE_ROOMS, slot_id, "owners"],
            int_values(&next_owners),
        )? {
            changed = true;
        }
    }

    Ok(SetDormOwnerOutcome {
        changed,
        reject: None,
    })
}
