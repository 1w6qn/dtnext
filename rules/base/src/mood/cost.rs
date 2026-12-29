use super::*;

pub(super) fn write_room_ap_cost(
    state: &mut PlayerState,
    info: &RoomSlot,
    all: i64,
    personal: &BTreeMap<i64, i64>,
) -> RuleResult {
    let room = info.room_type.as_str();
    let slot = info.slot_id.as_str();
    match room {
        "MANUFACTURE" | "TRADING" => {
            let path = ["building", "rooms", room, slot, "buff", "apCost", "all"];
            if state.get_i64_or_zero(&path) != all {
                state.set_i64(&path, all)?;
            }
        }
        "HIRE" | "POWER" | "MEETING" => {}
        "RECYCLE" if crate::recycle::mood_cost_projection_enabled(state) => {}
        _ => return Ok(()),
    }
    write_personal_ap_cost(state, room, slot, personal)
}

/// 换班或涣散后旧条目写零，客户端视同缺失，delta 只需改写路径。
pub(super) fn write_personal_ap_cost(
    state: &mut PlayerState,
    room: &str,
    slot: &str,
    personal: &BTreeMap<i64, i64>,
) -> RuleResult {
    let base = ["building", "rooms", room, slot, "buff", "apCost", "self"];
    let existing = state.object_keys(&base).unwrap_or_default();
    let mut write = |key: &str, value| {
        let path = ["building", "rooms", room, slot, "buff", "apCost", "self", key];
        write_i64_count(state, &path, value)
    };
    for key in existing {
        if key.parse::<i64>().is_ok_and(|id| !personal.contains_key(&id)) {
            write(&key, 0)?;
        }
    }
    for (inst, &value) in personal {
        write(&inst.to_string(), value)?;
    }
    Ok(())
}
