use super::assignment::{
    assign_in_rooms, locked_trainees, tracked_training_conflict, validate_assignment,
};
use super::batch::with_current_preset_mood;
use super::dorm::locked_rest_seats;
use super::*;

pub(super) fn apply_preset(
    state: &mut PlayerState, package: Option<&Package>, now: i64,
    rooms: &mut [RoomSeats<'_>], index: usize, ids: &[i64],
) -> RuleResult {
    clear_other_rooms(state, rooms, index, &working_members(ids))?;
    rooms[index].assign(state, package, now, ids, Assignment::Batch)?;
    Ok(())
}

pub(super) fn clear_other_rooms(
    state: &mut PlayerState,
    rooms: &mut [RoomSeats<'_>],
    index: usize,
    wanted: &HashSet<i64>,
) -> RuleResult<bool> {
    let mut changed = false;
    if !wanted.is_empty() {
        for (other, room) in rooms.iter_mut().enumerate() {
            if other != index {
                changed |= room.clear(state, wanted, &[])? > 0;
            }
        }
    }
    Ok(changed)
}

pub(super) fn positional_changes(before: &[i64], after: &[Value]) -> usize {
    (0..before.len().max(after.len()))
        .filter(|&index| {
            let old = before.get(index).copied().unwrap_or(-1);
            let new = after.get(index).and_then(Value::as_i64).unwrap_or(-1);
            old != new
        })
        .count()
}

pub(super) fn preset_limit(package: &Package, room: &str) -> Option<usize> {
    let config = package.record(BUILDING_TABLE, "SlotPrequeDatas", room)?;
    if config.bool("IsPreque") != Some(true) {
        return None;
    }
    usize::try_from(config.i64("PrequeNum")?).ok().filter(|n| *n > 0)
}

/// 锁床或调入锁定床位时，清空该干员在工作预设中的席位，保留其余座次。
pub fn clear_locked_workers_from_presets(
    state: &mut PlayerState,
    locked_workers: &HashSet<i64>,
) -> RuleResult {
    if locked_workers.is_empty() {
        return Ok(());
    }
    let Some(slots) = state.object_snapshot(&["building", "roomSlots"]) else {
        return Ok(());
    };
    for (slot_id, slot) in slots.entries() {
        let room_type = some_or!(slot.get_str("roomId"), continue);
        let room_type = room_type.as_ref();
        // V080 slotPrequeDatas 中的工作区；宿舍、训练室、加工站及活动室不在其内。
        if !matches!(
            room_type,
            "CONTROL" | "MEETING" | "MANUFACTURE" | "TRADING" | "POWER" | "HIRE" | "RECYCLE"
        ) {
            continue;
        }
        let path = ["building", "rooms", room_type, slot_id, "presetQueue"];
        let Some(Value::Array(mut groups)) = state.get(&path) else {
            continue;
        };
        let mut changed = false;
        for group in groups.iter_mut().filter_map(Value::as_array_mut) {
            for seat in group {
                if seat.as_i64().is_some_and(|id| locked_workers.contains(&id)) {
                    *seat = Value::from(-1);
                    changed = true;
                }
            }
        }
        if changed {
            state.set_value(&path, Value::Array(groups))?;
        }
    }
    Ok(())
}

fn locked_dorm_members(state: &mut PlayerState, rooms: &[RoomSeats<'_>]) -> HashSet<i64> {
    let mut members = HashSet::new();
    for room in rooms {
        if room.row.get_str("roomId").as_deref() == Some(DORMITORY_ROOM) {
            let locks = locked_rest_seats(state, room.id);
            members.extend(room.seats().iter().zip(locks).filter_map(|(seat, locked)| {
                seat.as_i64().filter(|id| locked && *id > 0)
            }));
        }
    }
    members
}

// 快速切换不能调走训练位（含空闲学员）和宿舍锁定区。
pub(super) fn preset_exclusions(
    state: &mut PlayerState, rooms: &[RoomSeats<'_>], locked: &[TrainingLock],
) -> HashSet<i64> {
    let mut blocked = locked_dorm_members(state, rooms);
    blocked.extend(rooms.iter()
        .filter(|room| room.row.get_str("roomId").as_deref() == Some(TRAINING_ROOM))
        .filter_map(RoomSeats::trainee));
    blocked.extend(locked.iter().map(|lock| lock.inst));
    blocked
}

/// PRTS《罗德岛基建》r440697：工作成员相同即视为已应用，座次和空位不参与比较。
fn working_members(ids: &[i64]) -> HashSet<i64> {
    ids.iter().copied().filter(|id| *id > 0).collect()
}

pub(crate) fn exact_seats(group: &Value) -> Option<Vec<i64>> {
    // 保留座次，损坏的条目不能使后续干员前移。
    group.as_array()?.iter().map(Value::as_i64).collect()
}

pub(super) fn pick_for_slot(
    state: &mut PlayerState,
    package: Option<&Package>,
    rooms: &[RoomSeats<'_>],
    locked: &[TrainingLock],
    slot: &str,
) -> Option<(usize, Vec<i64>)> {
    let index = rooms.iter().position(|room| room.id == slot)?;
    let excluded = preset_exclusions(state, rooms, locked);
    let group = pick_highest_ap_preset(state, &rooms[index], &excluded, package)?;
    Some((index, group))
}

pub(super) fn pick_highest_ap_preset(
    state: &mut PlayerState,
    room: &RoomSeats<'_>,
    excluded: &HashSet<i64>,
    package: Option<&Package>,
) -> Option<Vec<i64>> {
    let room_id = room.row.get_str("roomId")?;
    let Value::Array(queue) = state.get(&["building", "rooms", &room_id, room.id, "presetQueue"])?
    else {
        return None;
    };
    let working: HashSet<_> = room.occupied().collect();
    let mut best: Option<Vec<i64>> = None;
    let mut best_ratio = -1.0_f64;
    let limit = match package {
        Some(package) => preset_limit(package, &room_id)?,
        None => queue.len(),
    };
    for ids in queue.iter().take(limit).filter_map(exact_seats) {
        let Ok(members) = validate_assignment(state, package, room, &ids) else { continue };
        if members.is_empty() || members == working || !members.is_disjoint(excluded) {
            continue;
        }
        // 全员心情上限相同，先汇总原值，避免逐人折算比例时的舍入改变同分队列顺序。
        let Some(sum) = ids.iter().copied().filter(|&id| id > 0).try_fold(0.0, |sum, id| {
            let ap = read_building_ap(state, &id.to_string()).filter(|ap| *ap > 0.0)?;
            Some(sum + ap.min(FULL_AP as f64))
        }) else { continue };
        let ratio = sum / members.len() as f64;
        if ratio > best_ratio {
            best_ratio = ratio;
            best = Some(ids);
        }
    }
    best
}

pub(super) fn preset_queue_locked(state: &mut PlayerState, room_slot_id: &str) -> bool {
    crate::ext::ext_get(state, &["building", "presetQueues", room_slot_id, "locked"])
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsePresetOutcome {
    pub applied: bool,
    pub char_inst_ids: Vec<i64>,
}

/// 省略 index 时才按心情自动选组。显式选择无效时须在结算前拒绝。
pub fn use_one_preset_queue_at(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
    index: Option<i64>,
) -> RuleResult<UsePresetOutcome> {
    let index = some_or!(index, return use_one_preset_queue(state, package, now, room_slot_id));
    let Ok(index) = usize::try_from(index) else {
        return Ok(UsePresetOutcome::default());
    };
    let (room_type, queue) = some_or!(read_preset_queue(state, room_slot_id), return Ok(UsePresetOutcome::default()));
    let group = some_or!(queue.get(index).and_then(exact_seats), return Ok(UsePresetOutcome::default()));
    if package.is_some_and(|pkg| preset_limit(pkg, &room_type).is_none_or(|n| index >= n)) {
        return Ok(UsePresetOutcome::default());
    }
    let slots = room_slots(state);
    let mut rooms = RoomSeats::load(&slots);
    let members = working_members(&group);
    if members.is_empty()
        || rooms.iter().find(|room| room.id == room_slot_id)
            .is_some_and(|room| members == room.occupied().collect::<HashSet<_>>())
        || !members.is_disjoint(&locked_dorm_members(state, &rooms))
        || group.iter().filter(|id| **id > 0).any(|id| {
            !state.object_row(&["building", "chars", &id.to_string()]).is_some_and(|row| row.is_object())
        })
    {
        return Ok(UsePresetOutcome::default());
    }
    let outcome = assign_in_rooms(state, package, now, &mut rooms, room_slot_id, &group)?;
    if outcome.reject.is_some() {
        return Ok(UsePresetOutcome::default());
    }
    Ok(UsePresetOutcome {
        applied: true,
        char_inst_ids: group,
    })
}

pub fn use_one_preset_queue(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
) -> RuleResult<UsePresetOutcome> {
    with_current_preset_mood(state, package, now, |state| {
        let outcome = apply_auto_preset_queue(state, package, now, room_slot_id)?;
        let applied = outcome.applied;
        Ok((outcome, applied))
    })
}

fn apply_auto_preset_queue(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
) -> RuleResult<UsePresetOutcome> {
    let slots = room_slots(state);
    let mut rooms = RoomSeats::load(&slots);
    let locked = locked_trainees(state);
    let Some((index, group)) = pick_for_slot(state, package, &rooms, &locked, room_slot_id) else {
        tracing::info!(
            slot = room_slot_id,
            "useOnePresetQueue: no applicable preset group; no-op"
        );
        return Ok(UsePresetOutcome::default());
    };
    if crate::specialization::TRAINING_ASSIST.enabled(state)
        && tracked_training_conflict(&locked, room_slot_id, &group).is_some()
    {
        return Ok(UsePresetOutcome::default());
    }
    crate::accrue::accrue_building_outputs_to(state, package, now)?;
    apply_preset(state, package, now, &mut rooms, index, &group)?;
    tracing::info!(
        slot = room_slot_id,
        chars = ?group,
        "useOnePresetQueue applied"
    );
    crate::accrue::refresh_staffing(state, package, now)?;

    Ok(UsePresetOutcome {
        applied: true,
        char_inst_ids: group,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresetQueueOutcome {
    pub applied: bool,
    pub changed: bool,
    pub queue_len: usize,
}

pub fn add_preset_queue(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    char_inst_ids: Option<&[i64]>,
) -> RuleResult<PresetQueueOutcome> {
    save_preset_group(state, package, room_slot_id, None, char_inst_ids)
}

pub fn edit_preset_queue(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    index: Option<i64>,
    queue: Option<&[i64]>,
) -> RuleResult<PresetQueueOutcome> {
    let list = some_or!(queue, return Ok(PresetQueueOutcome::default()));
    save_preset_group(state, package, room_slot_id, Some(index.unwrap_or(0)), Some(list))
}

fn save_preset_group(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    replace: Option<i64>,
    char_inst_ids: Option<&[i64]>,
) -> RuleResult<PresetQueueOutcome> {
    let Some((room_type, mut groups)) = read_preset_queue(state, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let queue_len = groups.len();
    let rejected = PresetQueueOutcome { queue_len, ..Default::default() };
    let index = match replace {
        Some(index) => some_or!(preset_index(index, queue_len), return Ok(rejected)),
        None => queue_len,
    };
    if package.and_then(|pkg| preset_limit(pkg, &room_type)).is_none_or(|limit| index >= limit) {
        return Ok(rejected);
    }
    let assigned;
    let ids = if let Some(list) = char_inst_ids {
        list
    } else {
        assigned = current_assignment(state, room_slot_id);
        // 原生新增空槽时，只复制尚未加入过本房预设的当前班组。
        let overlaps = groups
            .iter()
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(Value::as_i64)
            .any(|id| id > 0 && assigned.contains(&id));
        if assigned.iter().any(|id| *id > 0) && !overlaps {
            assigned.as_slice()
        } else {
            &[]
        }
    };
    if !valid_preset_members(state, package, room_slot_id, ids) {
        return Ok(rejected);
    }
    let group = Value::from(ids);
    if let Some(current) = groups.get_mut(index) {
        if *current == group {
            return Ok(PresetQueueOutcome { applied: true, changed: false, queue_len });
        }
        *current = group;
    } else {
        groups.push(group);
    }
    write_preset_queue(state, &room_type, room_slot_id, groups)
}

fn preset_index(index: i64, len: usize) -> Option<usize> {
    usize::try_from(index).ok().filter(|&index| index < len)
}

pub fn delete_preset_queue(
    state: &mut PlayerState,
    room_slot_id: &str,
    index: Option<i64>,
) -> RuleResult<PresetQueueOutcome> {
    let Some((room_type, mut groups)) = read_preset_queue(state, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let Some(index) = preset_index(index.unwrap_or(0), groups.len()) else {
        return Ok(PresetQueueOutcome { queue_len: groups.len(), ..Default::default() });
    };
    groups.remove(index);
    write_preset_queue(state, &room_type, room_slot_id, groups)
}

fn valid_preset_members(
    state: &mut PlayerState, package: Option<&Package>, slot_id: &str, ids: &[i64],
) -> bool {
    let slots = room_slots(state);
    let rooms = RoomSeats::load(&slots);
    let Some(room) = rooms.iter().find(|room| room.id == slot_id) else { return false };
    let locked = locked_dorm_members(state, &rooms);
    room.row.get_i64("state") == Some(2)
        && !ids.iter().any(|id| locked.contains(id))
        && validate_assignment(state, package, room, ids).is_ok()
}

fn read_preset_queue(
    state: &mut PlayerState,
    room_slot_id: &str,
) -> Option<(String, Vec<Value>)> {
    let room_type = state
        .get_str(&["building", "roomSlots", room_slot_id, "roomId"])
        .filter(|id| !id.is_empty())?;
    let room = state
        .object_row(&["building", "rooms", &room_type, room_slot_id])
        .filter(|room| room.is_object())?;
    let groups = match room.get_value("presetQueue") {
        Some(Value::Array(groups)) => groups,
        _ => Vec::new(),
    };
    Some((room_type, groups))
}

fn write_preset_queue(
    state: &mut PlayerState,
    room_type: &str,
    room_slot_id: &str,
    groups: Vec<Value>,
) -> RuleResult<PresetQueueOutcome> {
    let queue_len = groups.len();
    let changed = state.set_value(
        &["building", "rooms", room_type, room_slot_id, "presetQueue"],
        Value::Array(groups),
    )?;
    Ok(PresetQueueOutcome { applied: true, changed, queue_len })
}
