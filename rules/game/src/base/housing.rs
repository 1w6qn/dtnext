// 私人宿舍的 owners 和干员的 privateRooms 必须双向一一对应。客户端用 -1 清空归属。

use dtnext_rules_core::prelude::*;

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

fn owners(value: &Value) -> Vec<i64> {
    value.array_items().filter_map(Value::as_i64).collect()
}

fn private_rooms(state: &mut PlayerState, key: &str) -> Vec<String> {
    state.get(&["building", "chars", key, "privateRooms"]).unwrap_or_default()
        .array_items().filter_map(Value::as_str).map(str::to_owned).collect()
}

pub fn set_private_dorm_owner(
    state: &mut PlayerState,
    slot_id: &str,
    char_inst_id: Option<i64>,
) -> RuleResult<SetDormOwnerOutcome> {
    let rejected = |reason| Ok(SetDormOwnerOutcome { changed: false, reject: Some(reason) });
    let private = state.get(&["building", "rooms", PRIVATE_ROOMS]).unwrap_or_default();
    let Some(room) = private.get(slot_id) else {
        tracing::warn!(slot = slot_id, "setPrivateDormOwner: unknown private room");
        return rejected(DormReject::UnknownPrivateRoom);
    };
    let Some(char_inst_id) = char_inst_id else {
        tracing::warn!(slot = slot_id, "setPrivateDormOwner: missing charInstId");
        return rejected(DormReject::MissingCharInst);
    };
    if char_inst_id <= 0 && char_inst_id != EMPTY_CHAR_INST {
        return rejected(DormReject::InvalidCharInst);
    }
    let new_key = char_inst_id.to_string();
    if char_inst_id > 0 && (!state.contains(&["troop", "chars", &new_key])
        || !state.contains(&["building", "chars", &new_key]))
    {
        return rejected(DormReject::UnknownCharInst);
    }

    let mut changed = false;
    let previous = owners(&room["owners"]);
    for &old_id in &previous {
        if old_id <= 0 || old_id == char_inst_id {
            continue;
        }
        let key = old_id.to_string();
        let mut rooms = private_rooms(state, &key);
        let count = rooms.len();
        rooms.retain(|room| room != slot_id);
        if count != rooms.len() {
            changed |= state.set_value(&["building", "chars", &key, "privateRooms"], json!(rooms))?;
        }
    }

    if state.contains(&["building", "chars", &new_key]) {
        let current = private_rooms(state, &new_key);
        for other_slot in current.iter().filter(|slot| slot.as_str() != slot_id) {
            let path = ["building", "rooms", PRIVATE_ROOMS, other_slot.as_str(), "owners"];
            let mut ids = owners(&state.get(&path).unwrap_or_default());
            let count = ids.len();
            ids.retain(|id| *id != char_inst_id);
            if ids.len() != count {
                changed |= state.set_value(&path, json!(ids))?;
            }
        }
        if current != [slot_id] {
            changed |= state.set_value(&["building", "chars", &new_key, "privateRooms"], json!([slot_id]))?;
        }
    }
    let next: &[i64] = if char_inst_id == EMPTY_CHAR_INST { &[] } else { std::slice::from_ref(&char_inst_id) };
    if previous != next {
        changed |= state.set_value(&["building", "rooms", PRIVATE_ROOMS, slot_id, "owners"], json!(next))?;
    }
    Ok(SetDormOwnerOutcome { changed, reject: None })
}
