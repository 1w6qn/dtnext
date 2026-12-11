//! 预设队列元数据：/building/changePresetName 与 /building/editLockQueue。
//!
//! 参考实现（DoctorateTs app/game/modules/building/logic/misc.ts:changePresetName / editLockQueue）：
//! - 官方线格式里房间的 `presetQueue` 只是干员组数组，没有名称/锁定概念；名称与锁定是私服扩展，
//!   存在 `building.presetQueues[slotId]`（`{name, locked}`）这层元数据里；
//! - `editLockQueue` 的 CS 形态是 `{lockPos: {slotId: number[]}}` → 写
//!   `rooms.DORMITORY[slotId].lockQueue`（CS PlayerBuildingDormitory.lockQueue，官方线格式此前无写入方）；
//! - 旧形态 `{slotId, locked}` 写 `presetQueues[slotId].locked`，且只对真实存在的宿舍槽位建档（fail-closed）。

use std::collections::HashSet;

use anyhow::Result;

use crate::ext::{ext_get, ext_set};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

/// `/building/changePresetName` 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PresetNameOutcome {
    pub applied: bool,
    pub slot_id: String,
    pub name: String,
}

/// 数字槽位属于家具装扮预设，其余槽位沿用私服排班扩展。
pub fn change_preset_name(
    state: &mut PlayerState,
    slot_id: Option<&str>,
    name: Option<&str>,
) -> Result<PresetNameOutcome> {
    let mut out = PresetNameOutcome::default();
    let Some(slot_id) = slot_id.filter(|value| !value.is_empty()) else {
        return Ok(out);
    };
    let name = name.unwrap_or_default().to_string();
    if slot_id.parse::<u64>().is_ok() {
        let path = ["building", "diyPresetSolutions", slot_id];
        let has_preset = state.get(&path).is_some_and(|value| value["solution"].is_object());
        if !has_preset {
            return Ok(out);
        }
        state.set_value(&["building", "diyPresetSolutions", slot_id, "name"], json!(name))?;
        out.applied = true;
        out.slot_id = slot_id.to_string();
        out.name = name;
        return Ok(out);
    }
    let mut queues = preset_queues(state);
    let mut entry = slot_entry(&queues, slot_id);
    entry.insert("name".to_string(), Value::String(name.clone()));
    queues.insert(slot_id.to_string(), Value::Object(entry));
    ext_set(state, &["building", "presetQueues"], Value::Object(queues))?;
    out.applied = true;
    out.slot_id = slot_id.to_string();
    out.name = name;
    Ok(out)
}

/// `/building/editLockQueue` 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LockQueueOutcome {
    pub applied: bool,
    /// 实际写入的宿舍槽位数。
    pub updated: i64,
}

/// 写入宿舍锁定队列（lockPos 优先），否则写预设队列元数据的 locked 标记。
pub fn edit_lock_queue(
    state: &mut PlayerState,
    lock_pos: Option<&Value>,
    slot_id: Option<&str>,
    locked: Option<bool>,
) -> Result<LockQueueOutcome> {
    let mut out = LockQueueOutcome::default();
    if let Some(entries) = lock_pos.and_then(Value::as_object) {
        let mut locked_workers = HashSet::new();
        for (dorm_slot, queue) in entries {
            if dorm_slot.is_empty() {
                continue;
            }
            let Some(queue) = queue.as_array() else {
                continue;
            };
            if state
                .get(&["building", "rooms", "DORMITORY", dorm_slot])
                .is_none()
            {
                continue;
            }
            let positions = queue
                .iter()
                .filter_map(|value| {
                    value
                        .as_i64()
                        .or_else(|| value.as_f64().map(|number| number as i64))
                })
                .collect::<Vec<_>>();
            // 原生确认框已提示预设冲突；lockPos 只提交床位，不会另发编辑预设请求。
            // 旧版非原生数据仍按原来的兼容规则写标志，不从它推断应清除的干员。
            let slot = ["building", "roomSlots", dorm_slot.as_str()];
            if queue.iter().all(|seat| matches!(seat.as_i64(), Some(0 | 1)))
                && state.get(&[slot[0], slot[1], slot[2], "roomId"])
                    .as_ref()
                    .and_then(Value::as_str) == Some("DORMITORY")
            {
                if let Some(Value::Array(occupants)) =
                    state.get(&[slot[0], slot[1], slot[2], "charInstIds"])
                {
                    for (&is_locked, occupant) in positions.iter().zip(&occupants) {
                        if is_locked == 1 {
                            if let Some(id) = occupant.as_i64().filter(|id| *id > 0) {
                                locked_workers.insert(id);
                            }
                        }
                    }
                }
            }
            state.set_value(
                &["building", "rooms", "DORMITORY", dorm_slot, "lockQueue"],
                json!(positions),
            )?;
            out.updated += 1;
        }
        clear_locked_workers_from_presets(state, &locked_workers)?;
        out.applied = out.updated > 0;
        return Ok(out);
    }
    let Some(slot_id) = slot_id.filter(|value| !value.is_empty()) else {
        return Ok(out);
    };
    if state
        .get(&["building", "rooms", "DORMITORY", slot_id])
        .is_none()
    {
        return Ok(out);
    }
    let mut queues = preset_queues(state);
    let mut entry = slot_entry(&queues, slot_id);
    entry.insert("locked".to_string(), Value::Bool(locked.unwrap_or(false)));
    queues.insert(slot_id.to_string(), Value::Object(entry));
    ext_set(state, &["building", "presetQueues"], Value::Object(queues))?;
    out.applied = true;
    out.updated = 1;
    Ok(out)
}

/// 宿舍确认上锁后，工作区预设中的同一干员让出其原格，用常规空位 -1 表示。
fn clear_locked_workers_from_presets(
    state: &mut PlayerState,
    locked_workers: &HashSet<i64>,
) -> Result<()> {
    if locked_workers.is_empty() {
        return Ok(());
    }
    let Some(Value::Object(slots)) = state.get(&["building", "roomSlots"]) else {
        return Ok(());
    };
    for (slot_id, slot) in slots {
        let Some(room_type) = slot["roomId"].as_str() else {
            continue;
        };
        // V080 slotPrequeDatas 中的工作区；宿舍、训练室、加工站及活动室不在其内。
        if !matches!(
            room_type,
            "CONTROL" | "MEETING" | "MANUFACTURE" | "TRADING" | "POWER" | "HIRE" | "RECYCLE"
        ) {
            continue;
        }
        let path = ["building", "rooms", room_type, slot_id.as_str(), "presetQueue"];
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


/// 读 building.presetQueues（缺失/非对象 → 空表）。
///
/// 注意：`PlayerState::set_value` 会把非整数 JSON 落成 Raw 字节叶子，
/// 所以这里必须整体读改写，不能先建空对象再往子路径写（会命中 non-object）。
fn preset_queues(state: &mut PlayerState) -> serde_json::Map<String, Value> {
    match ext_get(state, &["building", "presetQueues"]) {
        Some(Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    }
}

/// 取某个槽位的元数据对象（缺失/非对象 → 空对象）。
fn slot_entry(
    queues: &serde_json::Map<String, Value>,
    slot_id: &str,
) -> serde_json::Map<String, Value> {
    queues
        .get(slot_id)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}
