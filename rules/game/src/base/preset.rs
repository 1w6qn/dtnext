// 原生 presetQueue 只存干员组，扩展名称和锁定标记另存于 presetQueues。

use dtnext_rules_core::prelude::*;
use std::collections::HashSet;

use anyhow::Result;

use crate::ext::{ext_get, ext_set};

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
    let slot_id = some_or!(slot_id.filter(|id| !id.is_empty()), return Ok(PresetNameOutcome::default()));
    let name = name.unwrap_or_default().to_owned();
    if slot_id.parse::<u64>().is_ok() {
        let path = ["building", "diyPresetSolutions", slot_id];
        if !state.get(&path).is_some_and(|value| value["solution"].is_object()) {
            return Ok(PresetNameOutcome::default());
        }
        state.set_value(&["building", "diyPresetSolutions", slot_id, "name"], json!(name))?;
    } else {
        set_queue_field(state, slot_id, "name", json!(name))?;
    }
    Ok(PresetNameOutcome { applied: true, slot_id: slot_id.to_owned(), name })
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LockQueueOutcome {
    pub applied: bool,
    pub updated: i64,
}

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
            let queue = some_or!(queue.as_array(), continue);
            if !state.contains(&["building", "rooms", "DORMITORY", dorm_slot]) {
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
            if queue.iter().all(|seat| matches!(seat.as_i64(), Some(0 | 1)))
                && state.get_str(&["building", "roomSlots", dorm_slot, "roomId"]).as_deref() == Some("DORMITORY")
            {
                let occupants = state.get(&["building", "roomSlots", dorm_slot, "charInstIds"]).unwrap_or_default();
                locked_workers.extend(positions.iter().zip(occupants.array_items()).filter_map(|(&lock, id)| {
                    id.as_i64().filter(|id| lock == 1 && *id > 0)
                }));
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
    let slot_id = some_or!(slot_id.filter(|value| !value.is_empty()), return Ok(out));
    if !state.contains(&["building", "rooms", "DORMITORY", slot_id]) {
        return Ok(out);
    }
    set_queue_field(state, slot_id, "locked", Value::Bool(locked.unwrap_or(false)))?;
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

// 状态层会把 JSON 对象存为 Raw 叶子，预设元数据必须整体读写。
fn set_queue_field(state: &mut PlayerState, slot: &str, field: &str, value: Value) -> Result<()> {
    let path = ["building", "presetQueues"];
    let mut queues = match ext_get(state, &path) {
        Some(Value::Object(queues)) => queues,
        _ => Map::new(),
    };
    let entry = queues.entry(slot).or_insert_with(|| json!({}));
    if !entry.is_object() {
        *entry = json!({});
    }
    entry[field] = value;
    ext_set(state, &path, Value::Object(queues))?;
    Ok(())
}
