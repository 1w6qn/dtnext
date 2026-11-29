//! 建筑配方解锁条件（`RequireRooms` / `RequireStages`），制造站与加工站共用。
//!
//! 语义对齐参考实现 `app/game/modules/building/unlocks.ts#isFormulaUnlocked`：
//! - `RequireRooms[]`：该房间类型的「曾达最高等级」≥ `RoomLevel`，且当前该类型房间数 ≥ `RoomCount`；
//!   曾达等级 = max(当前槽位等级, `dnExt.building.maxLevelReached[roomId]`)（降级不回退）；
//! - `RequireStages[]`：`dungeon.stages.<StageId>.state`（通关星数）≥ `Rank`；
//! - 两张列表都为空 = 无前置要求。内容包 `Weight` 只用于客户端默认配方的加权抽取，服务端不消费。
//!
//! 「曾达等级」落在服务端扩展分区 dnExt（永不下发客户端），由
//! `construction::touch_max_level` 在建造/升级成功时写入；旧存档没有该字段时以当前等级为准。

use std::collections::HashMap;

use dtnext_data::record::Record;
use dtnext_state::PlayerState;

use crate::construction::room_type_flag;
use crate::ext::{ext_get_i64, ext_object_keys};

/// 一条房间解锁要求（`RoomRequirement`；RoomId 是 RoomType 位标志）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomRequirement {
    pub room_flag: i64,
    pub room_level: i64,
    pub room_count: i64,
}

/// 一条关卡解锁要求（`dungeon.stages[stage_id].state` ≥ rank）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageRequirement {
    pub stage_id: String,
    pub rank: i64,
}

/// 房间类型的「当前数量 / 曾达最高等级」快照（一次遍历供多条配方判定复用）。
#[derive(Debug, Clone, Default)]
pub struct RoomUnlockSnapshot {
    /// 房间类型位标志 → 当前房间数。
    pub counts: HashMap<i64, i64>,
    /// 房间类型位标志 → 曾达最高等级。
    pub max_levels: HashMap<i64, i64>,
}

/// 解析 `RequireRooms`（缺字段/非法条目跳过；RoomLevel 缺省 1、RoomCount 缺省 1）。
pub fn parse_room_requirements(record: &Record<'_>) -> Vec<RoomRequirement> {
    let mut out = Vec::new();
    let Some(list) = record.list("RequireRooms") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(item) = list.table(i) else {
            continue;
        };
        out.push(RoomRequirement {
            room_flag: item.i64("RoomId").unwrap_or(0),
            room_level: item.i64("RoomLevel").unwrap_or(1),
            room_count: item.i64("RoomCount").unwrap_or(1),
        });
    }
    out
}

/// 解析 `RequireStages`（缺 StageId 的条目跳过；Rank 缺省 2，与参考实现 `_paramNum` 缺省一致）。
pub fn parse_stage_requirements(record: &Record<'_>) -> Vec<StageRequirement> {
    let mut out = Vec::new();
    let Some(list) = record.list("RequireStages") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(item) = list.table(i) else {
            continue;
        };
        let Some(stage_id) = item.str("StageId") else {
            continue;
        };
        out.push(StageRequirement {
            stage_id: stage_id.to_string(),
            rank: item.i64("Rank").unwrap_or(2),
        });
    }
    out
}

/// 聚合同一玩家的房间数量与曾达等级（dnExt 里的曾达等级并入，取较大者）。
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

/// 是否满足全部解锁要求（房间类型曾达等级/房间数 + 关卡通关星数）。
pub fn requirements_satisfied(
    state: &mut PlayerState,
    rooms: &[RoomRequirement],
    stages: &[StageRequirement],
) -> bool {
    let snapshot = room_unlock_snapshot(state);
    requirements_satisfied_with(state, rooms, stages, snapshot)
}

/// 同 `requirements_satisfied`，但房间快照由调用方给出（多条配方批量判定时避免重复遍历）。
pub fn requirements_satisfied_with(
    state: &mut PlayerState,
    rooms: &[RoomRequirement],
    stages: &[StageRequirement],
    snapshot: RoomUnlockSnapshot,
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
