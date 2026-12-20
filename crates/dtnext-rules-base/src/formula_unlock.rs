//! 配方按历史最高等级和当前房间数解锁，降级不会撤销已达到的等级。

use std::collections::HashMap;

use dtnext_state::PlayerState;

use crate::construction::room_type_flag;
use crate::ext::{ext_get_i64, ext_object_keys};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomRequirement {
    pub room_flag: i64,
    pub room_level: i64,
    pub room_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageRequirement {
    pub stage_id: String,
    pub rank: i64,
}

#[derive(Debug, Clone, Default)]
pub struct RoomUnlockSnapshot {
    pub counts: HashMap<i64, i64>,
    pub max_levels: HashMap<i64, i64>,
}

pub fn room_unlock_snapshot(state: &mut PlayerState) -> RoomUnlockSnapshot {
    let mut snapshot = RoomUnlockSnapshot::default();
    if let Some(slot_ids) = state.object_keys(&["building", "roomSlots"]) {
        for slot_id in slot_ids {
            let Some(room_id) = state.get_str(&["building", "roomSlots", &slot_id, "roomId"])
            else {
                continue;
            };
            let Some(flag) = room_type_flag(&room_id) else {
                continue;
            };
            let raw_level = state.get_i64(&["building", "roomSlots", &slot_id, "level"]).unwrap_or_default();
            let status = state.get_i64(&["building", "roomSlots", &slot_id, "state"]).unwrap_or_default();
            let level = crate::construction::completed_slot_level(status, raw_level);
            if level == 0 {
                continue;
            }
            *snapshot.counts.entry(flag).or_insert(0) += 1;
            let best = snapshot.max_levels.entry(flag).or_insert(0);
            if level > *best {
                *best = level;
            }
        }
    }
    // 服务端扩展字段：施工完工时记录的「曾达最高等级」（降级不回退）。
    for room_id in ext_object_keys(state, &["building", "maxLevelReached"]) {
        let Some(flag) = room_type_flag(&room_id) else {
            continue;
        };
        let reached = ext_get_i64(state, &["building", "maxLevelReached", &room_id]).unwrap_or(0);
        let best = snapshot.max_levels.entry(flag).or_insert(0);
        if reached > *best {
            *best = reached;
        }
    }
    snapshot
}

pub fn requirements_satisfied(
    state: &mut PlayerState,
    rooms: &[RoomRequirement],
    stages: &[StageRequirement],
) -> bool {
    let snapshot = room_unlock_snapshot(state);
    requirements_satisfied_with(state, rooms, stages, &snapshot)
}

pub fn requirements_satisfied_with(
    state: &mut PlayerState,
    rooms: &[RoomRequirement],
    stages: &[StageRequirement],
    snapshot: &RoomUnlockSnapshot,
) -> bool {
    for req in rooms {
        let reached = snapshot
            .max_levels
            .get(&req.room_flag)
            .copied()
            .unwrap_or(0);
        if reached < req.room_level {
            return false;
        }
        let count = snapshot.counts.get(&req.room_flag).copied().unwrap_or(0);
        if count < req.room_count {
            return false;
        }
    }
    for req in stages {
        let stars = state
            .get_i64(&["dungeon", "stages", &req.stage_id, "state"])
            .unwrap_or(0);
        if stars < req.rank {
            return false;
        }
    }
    true
}
