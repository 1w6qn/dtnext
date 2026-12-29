mod assignment;
mod batch;
pub mod construction;
pub mod diy;
mod dorm;
pub mod historical;
mod preset;
pub mod speed;

use assignment::{sync_training_room, TrainingLock};
pub use assignment::{assign_char, AssignOutcome, AssignReject};
pub use batch::{batch_change_work_char, BatchOutcome};
use dorm::{apply_dorm_entries, count_dorm_entries};
pub use dorm::{batch_rest_char, RestOutcome};
pub use preset::{
    add_preset_queue, clear_locked_workers_from_presets, delete_preset_queue, edit_preset_queue, PresetQueueOutcome,
    use_one_preset_queue, use_one_preset_queue_at, UsePresetOutcome,
};
pub(crate) use preset::exact_seats;

use crate::timeline::ActivationFlag;
use std::cell::OnceCell;
use std::collections::HashSet;
use std::sync::Arc;
use dtnext_rules_core::prelude::*;
use dtnext_state::{ObjectRow, ObjectSnapshot};
use crate::mood::read_building_ap;

pub use dtnext_rules_core::tables::BUILDING_TABLE;
pub use crate::construction::ROOMS_CONTAINER as ROOMS_FIELD;
pub const TRAINING_ROOM: &str = "TRAINING";
pub const DORMITORY_ROOM: &str = "DORMITORY";
pub const TRAINING_ROOMS_FIELD: &str = TRAINING_ROOM;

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

    fn completed(id: &str, room_type: String, row: ObjectRow<'_>) -> Option<Self> {
        let level = crate::construction::completed_level(row).filter(|&level| level > 0)?;
        Some(Self { slot_id: id.to_string(), room_type, level, members: members_of(row) })
    }

    pub(crate) fn registered(state: &mut PlayerState) -> Vec<Self> {
        let Some(rows) = state.object_rows(&["building", "roomSlots"]) else { return Vec::new() };
        Self::ordered(rows.filter_map(|(id, row)| Self::completed(id, row.get_str("roomId")?.into_owned(), row)))
    }

    /// 心情投影保留已建成但缺失房型的槽位。
    pub(crate) fn for_mood(state: &mut PlayerState) -> Option<Vec<Self>> {
        let rows = state.object_rows(&["building", "roomSlots"])?;
        Some(Self::ordered(rows.filter_map(|(id, row)| {
            let room_type = row.get_str("roomId").unwrap_or_default();
            Self::completed(id, room_type.into_owned(), row)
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
    occupied_ids(row.get_value("charInstIds"))
}

pub(crate) fn occupied_ids(value: Option<Value>) -> impl Iterator<Item = (usize, i64)> {
    let ids = match value {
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
    crate::construction::phase_record(package, room_id, level)?.i64("MaxStationedNum")
}

pub use crate::mood::MAX_AP as FULL_AP;
pub const TIMED_AUTO_PRESET: ActivationFlag = ActivationFlag(&["building", "timedAutoPresetSince"]);
pub const DORM_ENTRY_ORDER: ActivationFlag = ActivationFlag(&["building", "dormEntryOrderSince"]);

pub fn room_slots(state: &mut PlayerState) -> ObjectSnapshot {
    state.object_snapshot(&["building", "roomSlots"]).unwrap_or_default()
}

enum Assignment {
    Direct { tracked: bool },
    Batch,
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

    fn assign(
        &mut self, state: &mut PlayerState, package: Option<&Package>, now: i64,
        ids: &[i64], mode: Assignment,
    ) -> RuleResult<bool> {
        let room = self.row.get_str("roomId");
        let previous = (room.as_deref() == Some(DORMITORY_ROOM)).then(|| self.members());
        self.ids = OnceCell::from(Value::from(ids));
        let mut changed = self.write(state)?;
        if let Some(previous) = previous {
            count_dorm_entries(state, package, now, &previous, ids)?;
            if DORM_ENTRY_ORDER.enabled(state) {
                changed |= apply_dorm_entries(state, package, self.id, &previous, ids)?;
            } else if matches!(mode, Assignment::Direct { .. }) {
                changed |= crate::mood::apply_dorm_mood_exchange(state, package, self.id)? > 0;
            }
        } else if matches!(mode, Assignment::Direct { tracked: false })
            && room.as_deref() == Some(TRAINING_ROOM) && ids.len() >= 2
        {
            changed |= sync_training_room(state, self.id, ids[0], ids[1])?;
        }
        Ok(changed)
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

// 原生空请求按 PRTS《罗德岛基建》及「相见欢」锁位公告安排休息。满心情者仅在床位被替换时离开。

pub(crate) fn current_assignment(state: &mut PlayerState, room_slot_id: &str) -> Vec<i64> {
    match state.get(&["building", "roomSlots", room_slot_id, "charInstIds"]) {
        Some(Value::Array(ids)) => ids.iter().filter_map(Value::as_i64).collect(),
        _ => Vec::new(),
    }
}
