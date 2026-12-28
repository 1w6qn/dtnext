use crate::building_timeline::ActivationFlag;
use std::cell::OnceCell;
use std::collections::HashSet;
use std::sync::Arc;
use dtnext_rules_core::prelude::*;
use dtnext_state::{ObjectRow, ObjectSnapshot};
use crate::mood::read_building_ap;

pub use dtnext_rules_core::tables::BUILDING_TABLE;
pub const ROOMS_FIELD: &str = "Rooms";
pub const TRAINING_ROOM: &str = "TRAINING";
pub const DORMITORY_ROOM: &str = "DORMITORY";
pub const TRAINING_ROOMS_FIELD: &str = "TRAINING";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomSlot {
    pub slot_id: String,
    pub room_type: String,
    pub level: i64,
    pub members: Vec<i64>,
}

impl RoomSlot {
    fn ordered(slots: impl Iterator<Item = Self>) -> Vec<Self> {
        let mut slots: Vec<_> = slots.collect();
        slots.sort_unstable_by(|a, b| a.slot_id.cmp(&b.slot_id));
        slots
    }

    pub(crate) fn registered(state: &mut PlayerState) -> Vec<Self> {
        let Some(rows) = state.object_rows(&["building", "roomSlots"]) else { return Vec::new() };
        Self::ordered(rows.filter_map(|(id, row)| {
            Some(Self {
                slot_id: id.to_string(),
                room_type: row.get_str("roomId")?.into_owned(),
                level: row.get_i64("level").unwrap_or(1),
                members: members_of(row),
            })
        }))
    }

    /// 心情投影保留缺失房型的槽位，未建成的宿舍不计入进驻。
    pub(crate) fn for_mood(state: &mut PlayerState) -> Option<Vec<Self>> {
        let rows = state.object_rows(&["building", "roomSlots"])?;
        Some(Self::ordered(rows.map(|(id, row)| {
            let room_type = row.get_str("roomId").unwrap_or_default();
            let dorm = room_type == DORMITORY_ROOM;
            let level = dorm.then(|| crate::diy::completed_dorm_level_of(row)).flatten()
                .or_else(|| row.get_i64("level"))
                .unwrap_or(1);
            Self {
                slot_id: id.to_string(),
                room_type: room_type.into_owned(),
                level,
                members: if dorm && level == 0 { Vec::new() } else { members_of(row) },
            }
        })))
    }
}

pub(crate) fn slot_ids(state: &mut PlayerState, room: &str) -> Vec<String> {
    let Some(rows) = state.object_rows(&["building", "roomSlots"]) else { return Vec::new() };
    let mut ids: Vec<_> = rows.filter(|(_, row)| row.get_str("roomId").as_deref() == Some(room))
        .map(|(slot, _)| slot.to_string())
        .collect();
    ids.sort_unstable();
    ids
}

pub fn occupied_seats(row: ObjectRow<'_>) -> impl Iterator<Item = (usize, i64)> {
    let ids = match row.get_value("charInstIds") {
        Some(Value::Array(ids)) => ids,
        _ => Vec::new(),
    };
    ids.into_iter().enumerate()
        .filter_map(|(seat, value)| Some((seat, value.as_i64().filter(|id| *id > 0)?)))
}

fn members_of(row: ObjectRow<'_>) -> Vec<i64> {
    occupied_seats(row).map(|(_, inst)| inst).collect()
}

pub(crate) fn seats(state: &mut PlayerState, slot: &str) -> impl Iterator<Item = (usize, i64)> {
    state.object_row(&["building", "roomSlots", slot])
        .map(occupied_seats).into_iter().flatten()
}

pub(crate) fn room_members(state: &mut PlayerState, slot: &str) -> impl Iterator<Item = i64> {
    seats(state, slot).map(|(_, inst)| inst)
}

pub fn room_capacity(package: &Package, room_id: &str, level: i64) -> Option<i64> {
    if level < 1 {
        return None;
    }
    let room = package.record(BUILDING_TABLE, ROOMS_FIELD, room_id)?;
    let phases = room.list("Phases")?;
    let phase = phases.table((level - 1) as usize)?;
    phase.i64("MaxStationedNum")
}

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

fn validate_assignment(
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

fn assign_in_rooms(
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
    let previous = (room_id == DORMITORY_ROOM).then(|| current.members());

    // 换班会改写房间 speed；先用旧速度推进到请求时刻，禁止把新速度追溯应用到历史区间。
    crate::accrue::accrue_building_outputs_to(state, package, now)?;
    let mut changed = replace_assignment(state, rooms, index, char_inst_ids, &wanted)?;

    if !tracked && room_id == TRAINING_ROOM && char_inst_ids.len() >= 2 {
        changed |= sync_training_room(state, room_slot_id, char_inst_ids[0], char_inst_ids[1])?;
    }

    if let Some(previous) = previous {
        count_dorm_entries(state, package, now, &previous, char_inst_ids)?;
        if DORM_ENTRY_ORDER.enabled(state) {
            changed |= apply_dorm_entries(
                state, package, room_slot_id, &previous, char_inst_ids,
            )?;
        } else {
            changed |= crate::mood::apply_dorm_mood_exchange(state, package, room_slot_id)? > 0;
        }
    }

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

struct TrainingLock {
    slot: Arc<str>,
    inst: i64,
}

fn locked_trainees(state: &mut PlayerState) -> Vec<TrainingLock> {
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

fn tracked_training_conflict(locked: &[TrainingLock], slot: &str, ids: &[i64]) -> Option<i64> {
    locked.iter().find_map(|lock| {
        let conflict = if lock.slot.as_ref() == slot {
            ids.get(1) != Some(&lock.inst) || ids.first() == Some(&lock.inst)
        } else {
            ids.contains(&lock.inst)
        };
        conflict.then_some(lock.inst)
    })
}

fn sync_training_room(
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

// 仅指定槽位时自动选组，空请求覆盖全基建。平均心情比例相同取靠前的组。

pub const FULL_AP: i64 = 8_640_000;
pub const TIMED_AUTO_PRESET: ActivationFlag = ActivationFlag(&["building", "timedAutoPresetSince"]);
pub const DORM_ENTRY_ORDER: ActivationFlag = ActivationFlag(&["building", "dormEntryOrderSince"]);

pub fn room_slots(state: &mut PlayerState) -> ObjectSnapshot {
    state.object_snapshot(&["building", "roomSlots"]).unwrap_or_default()
}

// 一轮排班按存档顺序保留各房间的座位。后续房间抢位时只改动命中的位置，保留其他原始值。
struct RoomSeats<'a> {
    id: &'a str,
    row: ObjectRow<'a>,
    ids: OnceCell<Value>,
}

impl<'a> RoomSeats<'a> {
    fn load(slots: &'a ObjectSnapshot) -> Vec<Self> {
        slots.entries().map(|(id, row)| Self { id, row, ids: OnceCell::new() }).collect()
    }

    fn ids(&self) -> &Value {
        self.ids.get_or_init(|| self.row.get_value("charInstIds").unwrap_or_default())
    }

    fn seats(&self) -> &[Value] {
        self.ids().as_array().map(Vec::as_slice).unwrap_or_default()
    }

    fn trainee(&self) -> Option<i64> {
        self.seats().get(1)?.as_i64().filter(|id| *id > 0)
    }

    fn members(&self) -> Vec<i64> {
        self.seats().iter().map(|id| id.as_i64().unwrap_or(-1)).collect()
    }

    fn occupied(&self) -> impl Iterator<Item = i64> + '_ {
        self.seats().iter().filter_map(Value::as_i64).filter(|id| *id > 0)
    }

    fn matches(&self, ids: &[i64]) -> bool {
        self.ids().as_array().is_some_and(|current| {
            current.iter().map(Value::as_i64).eq(ids.iter().copied().map(Some))
        })
    }

    fn clear(&mut self, state: &mut PlayerState, wanted: &HashSet<i64>, locks: &[bool]) -> RuleResult<usize> {
        self.ids();
        let Some(ids) = self.ids.get_mut().and_then(Value::as_array_mut) else { return Ok(0) };
        let mut removed = 0;
        for (index, id) in ids.iter_mut().enumerate() {
            if !locks.get(index).copied().unwrap_or(false) && id.as_i64().is_some_and(|id| wanted.contains(&id)) {
                *id = Value::from(-1);
                removed += 1;
            }
        }
        if removed > 0 {
            self.write(state)?;
        }
        Ok(removed)
    }

    fn write(&self, state: &mut PlayerState) -> RuleResult<bool> {
        let previous: Vec<_> = room_members(state, self.id).collect();
        let mut changed = state.set_value(&["building", "roomSlots", self.id, "charInstIds"], self.ids())?;
        for inst in previous {
            if self.occupied().any(|id| id == inst) {
                continue;
            }
            let key = inst.to_string();
            let path = ["building", "chars", &key, "roomSlotId"];
            if state.get_str(&path).as_deref() == Some(self.id) {
                changed |= state.set_value(&path, json!(""))?;
                changed |= state.set_i64(&["building", "chars", &key, "index"], -1)?;
            }
        }
        for (seat, value) in self.seats().iter().enumerate() {
            let Some(inst) = value.as_i64().filter(|id| *id > 0) else { continue };
            let key = inst.to_string();
            if state.contains(&["building", "chars", &key]) {
                changed |= state.set_value(&["building", "chars", &key, "roomSlotId"], json!(self.id))?;
                changed |= state.set_i64(&["building", "chars", &key, "index"], seat as i64)?;
            }
        }
        Ok(changed)
    }
}

fn count_dorm_entries(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    before: &[i64],
    after: &[i64],
) -> RuleResult {
    let Some(package) = package else { return Ok(()) };
    // 限时积分任务在未满心情的干员新进驻时计数，后续自然恢复不重复结算。
    let mut entrants = HashSet::new();
    let count = after.iter().copied().filter(|inst| {
        *inst > 0 && !before.contains(inst) && entrants.insert(*inst)
            && read_building_ap(state, &inst.to_string()).is_some_and(|ap| ap < FULL_AP as f64)
    }).count();
    crate::mission::on_collection_dorm_entry(state, package, now, count as i64)?;
    Ok(())
}

fn apply_dorm_entries(
    state: &mut PlayerState,
    package: Option<&Package>,
    slot: &str,
    before: &[i64],
    after: &[i64],
) -> RuleResult<bool> {
    let package = some_or!(package, return Ok(false));
    if before == after {
        return Ok(false);
    }
    let path = ["building", "dormEntryOrder", slot];
    let old_order = crate::ext::ext_get(state, &path);
    let retained = |id: i64| {
        id > 0 && after.iter().enumerate().any(|(seat, &next)| {
            next == id && before.get(seat) == Some(&id)
        })
    };
    // 保留未换位干员的进驻顺序；导入档缺少历史时用旧座位顺序作基线。
    let mut order = Vec::with_capacity(after.len());
    for id in old_order.as_ref().and_then(Value::as_array).into_iter().flatten()
        .filter_map(Value::as_i64)
        .chain(before.iter().copied())
        .filter(|&id| retained(id))
    {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    let mut exchanged = false;
    for id in after.iter().copied().filter(|&id| id > 0 && !retained(id)) {
        if order.contains(&id) {
            continue;
        }
        if let Some(&previous) = order.last() {
            exchanged |= crate::mood::exchange_dorm_pair(state, package, id, previous, highest_per_slot)?;
        }
        order.push(id);
    }
    if order.is_empty() {
        crate::ext::ext_remove(state, &path)?;
    } else {
        crate::ext::ext_set(state, &path, serde_json::json!(order))?;
    }
    Ok(exchanged)
}

fn with_current_preset_mood<T>(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    apply: impl FnOnce(&mut PlayerState) -> RuleResult<(T, bool)>,
) -> RuleResult<T> {
    if package.is_none()
        || !TIMED_AUTO_PRESET.enabled(state)
        || !crate::accrue::building_clock(state).is_some_and(|clock| clock < now)
    {
        return apply(state).map(|(outcome, _)| outcome);
    }
    // 选组和换班都在同一个候选态；没有适用预设时不提交额外结算。
    let mut prepared = state.fork();
    crate::accrue::accrue_building_outputs_to(&mut prepared, package, now)?;
    let (outcome, applied) = apply(&mut prepared)?;
    if applied {
        *state = prepared;
    }
    Ok(outcome)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchOutcome {
    /// 排班实际变化的干员数（按槽位逐位比较，缺位与 -1 等价）。
    pub changed_count: usize,
    pub changed_slots: Vec<String>,
    pub auto: bool,
}

pub fn batch_change_work_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: Option<&str>,
    char_inst_ids: Option<&[i64]>,
) -> RuleResult<BatchOutcome> {
    let apply = |state: &mut PlayerState| {
        apply_batch_change_work_char(state, package, now, room_slot_id, char_inst_ids)
    };
    if room_slot_id.is_none() || char_inst_ids.is_none() {
        with_current_preset_mood(state, package, now, apply)
    } else {
        apply(state).map(|(outcome, _)| outcome)
    }
}

fn apply_batch_change_work_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: Option<&str>,
    char_inst_ids: Option<&[i64]>,
) -> RuleResult<(BatchOutcome, bool)> {
    let slots = room_slots(state);
    let mut rooms = RoomSeats::load(&slots);
    let locked = locked_trainees(state);
    let mut targets = Vec::new();
    match (room_slot_id, char_inst_ids) {
        (None, _) => {
            let mut order: Vec<_> = (0..rooms.len()).collect();
            order.sort_unstable_by_key(|&index| rooms[index].id);
            let excluded = preset_exclusions(state, &rooms, &locked);
            for index in order {
                let room = &rooms[index];
                // 全局轮换只处理空岗和有涣散干员的工作区，不把健康班组换下来。
                let mut stationed = room.occupied().peekable();
                if stationed.peek().is_some()
                    && !stationed.any(|id| read_building_ap(state, &id.to_string()).is_some_and(|ap| ap <= 0.0))
                {
                    continue;
                }
                if let Some(group) = pick_highest_ap_preset(state, room, &excluded, package) {
                    targets.push((index, group));
                }
            }
        }
        (Some(sid), Some(list)) => {
            if let Some(index) = rooms.iter().position(|room| room.id == sid) {
                if validate_assignment(state, package, &rooms[index], list).is_ok() {
                    targets.push((index, list.to_vec()));
                }
            } else {
                tracing::warn!(slot = sid, "batchChangeWorkChar: unknown room slot");
            }
        }
        (Some(sid), None) => {
            if let Some(target) = pick_for_slot(state, package, &rooms, &locked, sid) {
                targets.push(target);
            } else {
                tracing::debug!(slot = sid, "batchChangeWorkChar: room has no preset queue");
            }
        }
    }

    targets.retain(|(index, group)| tracked_training_conflict(&locked, rooms[*index].id, group).is_none());
    let mut outcome = BatchOutcome { auto: room_slot_id.is_none(), ..BatchOutcome::default() };
    if targets.is_empty() {
        return Ok((outcome, false));
    }
    crate::accrue::accrue_building_outputs_to(state, package, now)?;
    if crate::specialization::TRAINING_ASSIST.enabled(state) {
        let locked = locked_trainees(state);
        targets.retain(|(index, group)| tracked_training_conflict(&locked, rooms[*index].id, group).is_none());
    }
    // 结算会推进训练状态，席位仍由排班写入。跨房抢位以最后一次排班为准。
    let originals: Vec<_> = targets.iter().map(|(index, _)| rooms[*index].members()).collect();
    for (index, group) in &targets {
        apply_preset(state, package, now, &mut rooms, *index, group)?;
    }
    let applied = !targets.is_empty();
    for ((index, _), before) in targets.into_iter().zip(originals) {
        let room = &rooms[index];
        let changed = positional_changes(&before, room.seats());
        if changed > 0 {
            outcome.changed_count += changed;
            outcome.changed_slots.push(room.id.to_owned());
        }
    }
    crate::accrue::refresh_staffing(state, package, now)?;
    Ok((outcome, applied))
}

fn apply_preset(
    state: &mut PlayerState, package: Option<&Package>, now: i64,
    rooms: &mut [RoomSeats<'_>], index: usize, ids: &[i64],
) -> RuleResult {
    let room = &rooms[index];
    let slot = room.id;
    let previous = (room.row.get_str("roomId").as_deref() == Some(DORMITORY_ROOM)).then(|| room.members());
    replace_assignment(state, rooms, index, ids, &working_members(ids))?;
    if let Some(previous) = previous {
        count_dorm_entries(state, package, now, &previous, ids)?;
        if DORM_ENTRY_ORDER.enabled(state) {
            apply_dorm_entries(state, package, slot, &previous, ids)?;
        }
    }
    Ok(())
}

fn replace_assignment(
    state: &mut PlayerState,
    rooms: &mut [RoomSeats<'_>],
    index: usize,
    ids: &[i64],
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
    let target = &mut rooms[index];
    target.ids = OnceCell::from(Value::from(ids));
    changed |= target.write(state)?;
    Ok(changed)
}

fn positional_changes(before: &[i64], after: &[Value]) -> usize {
    (0..before.len().max(after.len()))
        .filter(|&index| {
            let old = before.get(index).copied().unwrap_or(-1);
            let new = after.get(index).and_then(Value::as_i64).unwrap_or(-1);
            old != new
        })
        .count()
}

fn preset_limit(package: &Package, room: &str) -> Option<usize> {
    let config = package.record(BUILDING_TABLE, "SlotPrequeDatas", room)?;
    if config.bool("IsPreque") != Some(true) {
        return None;
    }
    usize::try_from(config.i64("PrequeNum")?).ok().filter(|n| *n > 0)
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
fn preset_exclusions(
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

fn preset_members(group: &Value) -> Option<Vec<i64>> {
    // 保留座次，损坏的条目不能使后续干员前移。
    group.as_array()?.iter().map(Value::as_i64).collect()
}

fn pick_for_slot(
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

fn pick_highest_ap_preset(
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
    for ids in queue.iter().take(limit).filter_map(preset_members) {
        let Ok(members) = validate_assignment(state, package, room, &ids) else { continue };
        if members.is_empty() || members == working || !members.is_disjoint(excluded) {
            continue;
        }
        let mut sum = 0.0_f64;
        let mut dispersed = false;
        for inst_id in ids.iter().copied().filter(|id| *id > 0) {
            match read_building_ap(state, &inst_id.to_string()) {
                Some(ap) if ap > 0.0 => {
                    sum += (ap / FULL_AP as f64).min(1.0);
                }
                Some(_) => {
                    dispersed = true;
                    break;
                }
                None => {}
            }
        }
        if dispersed {
            continue;
        }
        let ratio = sum / members.len() as f64;
        if ratio > best_ratio {
            best_ratio = ratio;
            best = Some(ids);
        }
    }
    best
}

// 原生空请求按 PRTS《罗德岛基建》及「相见欢」锁位公告安排休息。满心情者仅在床位被替换时离开。

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestOutcome {
    /// 被从岗位上清下来的占位数（同一干员占多个位置会多次计数）。
    pub removed: usize,
    /// 被安排进宿舍床位的干员数（含满心情让位后的重新入住）。
    pub filled: usize,
    pub changed: bool,
}

fn locked_rest_seats(state: &mut PlayerState, slot: &str) -> Vec<bool> {
    match state.get(&["building", "rooms", DORMITORY_ROOM, slot, "lockQueue"]) {
        Some(Value::Array(seats)) => seats.into_iter()
            .map(|seat| seat.as_bool().unwrap_or(seat.i64_or_zero() != 0))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn batch_rest_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_ids: Option<&[i64]>,
) -> RuleResult<RestOutcome> {
    let native = package.or_internal("自动休整需要内容包")?;
    let modern = super::historical::dorm_lock_active(native, now)
        .or_internal("未配置可用的自动休整锁位规则")?;
    crate::accrue::accrue_building_outputs_to(state, package, now)?;
    let mut outcome = RestOutcome::default();
    let locked: HashSet<i64> = if crate::specialization::TRAINING_ASSIST.enabled(state) {
        locked_trainees(state).into_iter().map(|lock| lock.inst).collect()
    } else {
        HashSet::new()
    };

    let slots = room_slots(state);
    let mut rooms = RoomSeats::load(&slots);
    if let Some(list) = char_inst_ids {
        let wanted: HashSet<i64> = list
            .iter()
            .copied()
            .filter(|id| *id > 0 && !locked.contains(id))
            .collect();
        if !wanted.is_empty() {
            rooms.sort_unstable_by_key(|room| room.id);
            for room in &mut rooms {
                let locks = if modern { locked_rest_seats(state, room.id) } else { Vec::new() };
                outcome.removed += room.clear(state, &wanted, &locks)?;
            }
        }
    }

    let occupied: HashSet<_> = rooms.iter().flat_map(RoomSeats::occupied).collect();
    let mut candidates: Vec<(i64, f64)> = state
        .object_keys(&["building", "chars"])
        .unwrap_or_default()
        .into_iter()
        .filter_map(|key| {
            let inst_id: i64 = key.parse().ok()?;
            if occupied.contains(&inst_id) || locked.contains(&inst_id) {
                return None;
            }
            let ap = read_building_ap(state, &key);
            if modern {
                ap.filter(|ap| (0.0..FULL_AP as f64).contains(ap)).map(|ap| (inst_id, ap))
            } else {
                (ap.unwrap_or(0.0) == 0.0).then_some((inst_id, 0.0))
            }
        })
        .collect();
    candidates.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

    if !candidates.is_empty() {
        let mut dorms: Vec<_> = rooms.into_iter()
            .filter(|room| room.row.get_str("roomId").as_deref() == Some(DORMITORY_ROOM))
            .collect();
        if modern {
            let floor_ranks = crate::intimacy::layout_dorm_storey_rank(native)?;
            dorms.sort_by_cached_key(|room| {
                let comfort = state.get_i64_or_zero(&["building", "rooms", DORMITORY_ROOM, room.id, "comfort"]);
                let floor = floor_ranks.get(room.id).copied().unwrap_or(i64::MAX);
                (std::cmp::Reverse(comfort), floor, room.id)
            });
        } else {
            dorms.sort_by(|a, b| b.seats().len().cmp(&a.seats().len()).then(a.id.cmp(b.id)));
        }

        let mut cursor = 0usize;
        for mut room in dorms {
            if cursor >= candidates.len() {
                break;
            }
            let sid = room.id;
            let locked = preset_queue_locked(state, sid);
            let seat_locks = if modern { locked_rest_seats(state, sid) } else { Vec::new() };
            // 新建宿舍与撤空后的 charInstIds 可以是 []，不代表没有空床。
            let level = crate::construction::completed_slot_level(
                room.row.get_i64_or_zero("state"), room.row.get_i64_or_zero("level"),
            );
            let capacity = some_or!(room_capacity(native, DORMITORY_ROOM, level), continue).max(0) as usize;
            let mut next = room.members();
            next.resize(next.len().max(capacity), -1);
            let start = cursor;
            for (index, id) in next.iter_mut().take(capacity).enumerate() {
                let Some(&(candidate, _)) = candidates.get(cursor) else { break };
                if seat_locks.get(index).copied().unwrap_or(false) {
                    continue;
                }
                if *id <= 0 || (!locked && read_building_ap(state, &id.to_string()).unwrap_or(0.0) >= FULL_AP as f64) {
                    *id = candidate;
                    cursor += 1;
                }
            }
            if cursor != start {
                outcome.filled += cursor - start;
                let previous = room.members();
                room.ids = OnceCell::from(Value::from(next.as_slice()));
                room.write(state)?;
                count_dorm_entries(state, package, now, &previous, &next)?;
                if DORM_ENTRY_ORDER.enabled(state) {
                    apply_dorm_entries(state, package, sid, &previous, &next)?;
                }
            }
        }
    }

    outcome.changed = outcome.removed > 0 || outcome.filled > 0;
    crate::accrue::refresh_staffing(state, package, now)?;
    Ok(outcome)
}

fn preset_queue_locked(state: &mut PlayerState, room_slot_id: &str) -> bool {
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
    let group = some_or!(queue.get(index).and_then(preset_members), return Ok(UsePresetOutcome::default()));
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
    let Some((room_type, mut groups)) = read_preset_queue(state, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    if package.and_then(|pkg| preset_limit(pkg, &room_type)).is_none_or(|limit| groups.len() >= limit) {
        return Ok(PresetQueueOutcome { queue_len: groups.len(), ..Default::default() });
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
        return Ok(PresetQueueOutcome { queue_len: groups.len(), ..Default::default() });
    }
    groups.push(Value::from(ids));
    write_preset_queue(state, &room_type, room_slot_id, groups)
}

fn preset_index(index: Option<i64>, len: usize) -> Option<usize> {
    usize::try_from(index.unwrap_or(0)).ok().filter(|&index| index < len)
}

pub fn delete_preset_queue(
    state: &mut PlayerState,
    room_slot_id: &str,
    index: Option<i64>,
) -> RuleResult<PresetQueueOutcome> {
    let Some((room_type, mut groups)) = read_preset_queue(state, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let Some(index) = preset_index(index, groups.len()) else {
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

pub fn edit_preset_queue(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    index: Option<i64>,
    queue: Option<&[i64]>,
) -> RuleResult<PresetQueueOutcome> {
    let list = some_or!(queue, return Ok(PresetQueueOutcome::default()));
    let Some((room_type, mut groups)) = read_preset_queue(state, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let queue_len = groups.len();
    let Some(index) = preset_index(index, queue_len) else {
        return Ok(PresetQueueOutcome { queue_len, ..Default::default() });
    };
    if package.and_then(|pkg| preset_limit(pkg, &room_type)).is_none_or(|limit| index >= limit)
        || !valid_preset_members(state, package, room_slot_id, list)
    {
        return Ok(PresetQueueOutcome { queue_len, ..Default::default() });
    }
    let group = Value::from(list);
    if groups[index] == group {
        return Ok(PresetQueueOutcome { applied: true, changed: false, queue_len });
    }
    groups[index] = group;
    write_preset_queue(state, &room_type, room_slot_id, groups)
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

pub(crate) fn current_assignment(state: &mut PlayerState, room_slot_id: &str) -> Vec<i64> {
    match state.get(&["building", "roomSlots", room_slot_id, "charInstIds"]) {
        Some(Value::Array(ids)) => ids.iter().filter_map(Value::as_i64).collect(),
        _ => Vec::new(),
    }
}
