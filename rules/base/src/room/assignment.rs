use super::preset::clear_other_rooms;
use super::*;

/// 派驻被拒绝的原因（业务拒绝：HTTP 200 + 空 delta，不写状态）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignReject {
    UnknownRoomSlot,
    InvalidRoom,
    InvalidInstance { inst_id: i64 },
    DuplicateInstance { inst_id: i64 },
    OverCapacity { assigned: i64, capacity: i64 },
    TrainingLocked { inst_id: i64 },
    TraineeNotEligible { inst_id: i64 },
}

pub(super) fn validate_assignment(
    state: &mut PlayerState, package: Option<&Package>, room: &RoomSeats<'_>, ids: &[i64],
) -> Result<HashSet<i64>, AssignReject> {
    let mut seen = HashSet::new();
    for &inst_id in ids {
        if inst_id == -1 {
            continue;
        }
        let key = inst_id.to_string();
        if inst_id <= 0 || !state.contains(&["troop", "chars", &key])
            || !state.contains(&["building", "chars", &key])
        {
            return Err(AssignReject::InvalidInstance { inst_id });
        }
        if !seen.insert(inst_id) {
            return Err(AssignReject::DuplicateInstance { inst_id });
        }
    }
    if seen.is_empty() {
        return Ok(seen);
    }
    let slot = room.row;
    let room_type = slot.get_str("roomId").unwrap_or_default();
    let level = slot.get_i64_or_zero("level");
    if slot.get_i64("state") != Some(2) || level < 1 || matches!(room_type.as_ref(), "" | "NONE") {
        return Err(AssignReject::InvalidRoom);
    }
    if let Some(package) = package {
        let assigned = seen.len() as i64;
        let Some(capacity) = room_capacity(package, &room_type, level) else {
            // FlatBuffers omit a zero MaxStationedNum; special passages have no seats.
            return Err(AssignReject::InvalidRoom);
        };
        if assigned > capacity || ids.iter().skip(capacity.max(0) as usize).any(|id| *id > 0) {
            return Err(AssignReject::OverCapacity { assigned, capacity });
        }
        if room_type == TRAINING_ROOM {
            // 席位 0 是助教，席位 1 才是学员。只验证新进学员，不能因旧档
            // 已在席或刚升满而阻止调整助教或撤出学员。
            let old_trainee = room.trainee();
            if let Some(inst_id) = ids.get(1).copied().filter(|id| *id > 0 && Some(*id) != old_trainee)
            {
                if !crate::specialization::can_select_trainee(state, package, inst_id, level) {
                    return Err(AssignReject::TraineeNotEligible { inst_id });
                }
            }
        }
    }
    Ok(seen)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AssignOutcome {
    pub changed: bool,
    pub reject: Option<AssignReject>,
}

pub fn assign_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
    char_inst_ids: &[i64],
) -> RuleResult<AssignOutcome> {
    let slots = room_slots(state);
    let mut rooms = RoomSeats::load(&slots);
    assign_in_rooms(state, package, now, &mut rooms, room_slot_id, char_inst_ids)
}

pub(super) fn assign_in_rooms(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rooms: &mut [RoomSeats<'_>],
    room_slot_id: &str,
    char_inst_ids: &[i64],
) -> RuleResult<AssignOutcome> {
    let Some((index, current)) = rooms.iter().enumerate()
        .find(|(_, room)| room.id == room_slot_id && room.row.is_object())
    else {
        tracing::warn!(slot = room_slot_id, "assignChar: unknown room slot");
        return Ok(AssignOutcome {
            changed: false,
            reject: Some(AssignReject::UnknownRoomSlot),
        });
    };
    let room_id = current.row.get_str("roomId").unwrap_or_default();
    let wanted = match validate_assignment(state, package, current, char_inst_ids) {
        Ok(members) => members,
        Err(reject) => return Ok(AssignOutcome { changed: false, reject: Some(reject) }),
    };

    let tracked = crate::specialization::TRAINING_ASSIST.enabled(state);
    let conflict = if tracked {
        tracked_training_conflict(&locked_trainees(state), room_slot_id, char_inst_ids)
    } else if room_id != TRAINING_ROOM {
        training_lock_conflict(state, char_inst_ids)
    } else {
        None
    };
    if let Some(inst_id) = conflict {
        tracing::warn!(slot = room_slot_id, inst_id, "assignChar: char is training, rejected");
        return Ok(AssignOutcome {
            changed: false,
            reject: Some(AssignReject::TrainingLocked { inst_id }),
        });
    }

    if (tracked || room_id != TRAINING_ROOM)
        && current.matches(char_inst_ids)
        && !rooms.iter().any(|room| room.id != room_slot_id && room.occupied().any(|id| wanted.contains(&id)))
    {
        return Ok(AssignOutcome { changed: current.write(state)?, reject: None });
    }
    // 换班会改写房间 speed；先用旧速度推进到请求时刻，禁止把新速度追溯应用到历史区间。
    crate::accrue::accrue_building_outputs_to(state, package, now)?;
    let mut changed = clear_other_rooms(state, rooms, index, &wanted)?;
    changed |= rooms[index].assign(state, package, now, char_inst_ids, Assignment::Direct { tracked })?;
    crate::accrue::refresh_staffing(state, package, now)?;

    Ok(AssignOutcome {
        changed,
        reject: None,
    })
}

fn training_lock_conflict(state: &mut PlayerState, char_inst_ids: &[i64]) -> Option<i64> {
    for (_, room) in state.object_rows(&["building", "rooms", TRAINING_ROOMS_FIELD])? {
        let trainee = room.member("trainee")?;
        if trainee.get_i64("state") != Some(1) {
            continue;
        }
        let inst_id = trainee.get_i64_or_zero("charInstId");
        if inst_id > 0 && char_inst_ids.contains(&inst_id) {
            return Some(inst_id);
        }
    }
    None
}

pub(super) struct TrainingLock {
    pub(super) slot: Arc<str>,
    pub(super) inst: i64,
}

pub(super) fn locked_trainees(state: &mut PlayerState) -> Vec<TrainingLock> {
    state.object_rows(&["building", "rooms", TRAINING_ROOMS_FIELD])
        .into_iter().flatten()
        .filter_map(|(slot, room)| {
            let trainee = room.member("trainee")?;
            let inst = trainee.get_i64("charInstId").filter(|id| *id > 0)?;
            matches!(trainee.get_i64("state"), Some(1 | 2))
                .then(|| TrainingLock { slot: Arc::clone(slot), inst })
        })
        .collect()
}

pub(super) fn tracked_training_conflict(locked: &[TrainingLock], slot: &str, ids: &[i64]) -> Option<i64> {
    locked.iter().find_map(|lock| {
        let conflict = if lock.slot.as_ref() == slot {
            ids.get(1) != Some(&lock.inst) || ids.first() == Some(&lock.inst)
        } else {
            ids.contains(&lock.inst)
        };
        conflict.then_some(lock.inst)
    })
}

pub(super) fn sync_training_room(
    state: &mut PlayerState,
    room_slot_id: &str,
    trainer: i64,
    trainee: i64,
) -> RuleResult<bool> {
    let mut changed = false;
    for (role, field, value) in [
        ("trainer", "charInstId", trainer),
        ("trainer", "state", if trainer > 0 { 3 } else { 0 }),
        ("trainee", "charInstId", trainee),
        ("trainee", "targetSkill", -1),
        ("trainee", "speed", 1),
        ("trainee", "state", if trainee > 0 { 3 } else { 0 }),
    ] {
        changed |= state.set_i64(&crate::specialization::seat_path(room_slot_id, role, field), value)?;
    }
    let progress = crate::specialization::seat_path(room_slot_id, "trainee", "processPoint");
    if !state.contains(&progress) {
        changed |= state.set_i64(&progress, 0)?;
    }
    Ok(changed)
}
