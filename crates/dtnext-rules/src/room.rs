//! 房间交互第一切片：/building/assignChar（干员派驻 / 换班）。
//!
//! 语义对齐 DoctorateTs app/game/modules/building/logic/chars.ts:660 的 assignChar：
//! - 未知房间槽位：不写状态、返回 UnknownRoomSlot（参考实现静默 no-op 并告警）；
//! - 进驻上限：building_data.Rooms[roomId].Phases[level-1].MaxStationedNum，超编拒绝；
//! - 训练锁：训练中（trainee.state == 1）的干员不可派到非训练室；
//! - 先把目标干员从所有房间的 charInstIds 中置 -1，再整体写入目标房间列表；
//! - 训练室（TRAINING）额外同步 trainer/trainee 结构。
//!
//! 本切片**未实现**（参考实现有、后续切片补）：宿舍「患难之交」心情互换
//! （_applyDormMoodExchange）与换班后的心情档位重算（_recomputeCharScales）——
//! 两者都依赖 buff 生效计算；因此换班后 building.chars[].changeScale 仍是旧值，
//! 直到后续切片实现 buff 系统。building.chars[].roomSlotId 参考实现同样不在
//! assignChar 里维护，这里保持 bug 兼容。

use std::collections::HashSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

/// 房间容量所在表与容器字段（manifest 里的字段名）。
pub const BUILDING_TABLE: &str = "building_data";
pub const ROOMS_FIELD: &str = "Rooms";
/// 训练室类型名（房间 slot 的 roomId 取值）。
pub const TRAINING_ROOM: &str = "TRAINING";
/// 训练室房间记录容器（building.rooms.TRAINING）。
pub const TRAINING_ROOMS_FIELD: &str = "TRAINING";

/// 读房间某一级的进驻上限。
///
/// 数据路径：building_data.Rooms[roomId].Phases[level-1].MaxStationedNum。
/// 房间/等级/字段缺失时返回 None（调用方不做上限校验）。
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
    /// 房间槽位不存在（客户端持有过期布局）。
    UnknownRoomSlot,
    /// 进驻人数超过房间等级上限。
    OverCapacity { assigned: i64, capacity: i64 },
    /// 干员正在训练，不能派到非训练室。
    TrainingLocked { inst_id: i64 },
}

/// 一次派驻的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AssignOutcome {
    /// 是否真的改了状态（同值写入为 false，不产生 delta）。
    pub changed: bool,
    /// 业务拒绝原因；Some 时 changed 必为 false。
    pub reject: Option<AssignReject>,
}

/// 派驻干员到房间槽位。
///
/// package 为 None（没有内容包）时跳过上限校验，其余语义不变。
pub fn assign_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    char_inst_ids: &[i64],
) -> Result<AssignOutcome, RuleError> {
    // 快照当前房间槽位（48 项，值很小）；后续写操作走单路径 delta。
    let slots = state
        .get(&["building", "roomSlots"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let Some(target) = slots.get(room_slot_id).and_then(Value::as_object) else {
        tracing::warn!(slot = room_slot_id, "assignChar: unknown room slot");
        return Ok(AssignOutcome {
            changed: false,
            reject: Some(AssignReject::UnknownRoomSlot),
        });
    };
    let room_id = target
        .get("roomId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let level = target.get("level").and_then(Value::as_i64).unwrap_or(1);

    // 进驻上限（官方按房间等级配置；无内容包时跳过）。
    let assigned = char_inst_ids.iter().filter(|id| **id > 0).count() as i64;
    if let Some(package) = package {
        if let Some(capacity) = room_capacity(package, &room_id, level) {
            if capacity > 0 && assigned > capacity {
                tracing::warn!(
                    slot = room_slot_id,
                    room = %room_id,
                    level,
                    assigned,
                    capacity,
                    "assignChar: over capacity, rejected"
                );
                return Ok(AssignOutcome {
                    changed: false,
                    reject: Some(AssignReject::OverCapacity { assigned, capacity }),
                });
            }
        }
    }

    // 训练锁：正在训练的干员不能派到非训练室。
    if room_id != TRAINING_ROOM {
        if let Some(inst_id) = training_lock_conflict(state, char_inst_ids) {
            tracing::warn!(
                slot = room_slot_id,
                inst_id,
                "assignChar: char is training, rejected"
            );
            return Ok(AssignOutcome {
                changed: false,
                reject: Some(AssignReject::TrainingLocked { inst_id }),
            });
        }
    }

    let wanted: HashSet<i64> = char_inst_ids
        .iter()
        .copied()
        .filter(|id| *id > 0)
        .collect();
    let mut changed = false;

    // 先从所有房间清掉这些干员（置 -1），避免同一位干员被两个房间同时派驻。
    if !wanted.is_empty() {
        for (slot_key, slot_value) in &slots {
            // 目标房间随后整体覆盖，不需要先清（避免同值重复写入导致非幂等）。
            if slot_key == room_slot_id {
                continue;
            }
            let Some(ids) = slot_value.get("charInstIds").and_then(Value::as_array) else {
                continue;
            };
            let mut next: Vec<Value> = Vec::with_capacity(ids.len());
            let mut slot_changed = false;
            for id in ids {
                if let Some(n) = id.as_i64() {
                    if wanted.contains(&n) {
                        next.push(Value::from(-1));
                        slot_changed = true;
                        continue;
                    }
                }
                next.push(id.clone());
            }
            if slot_changed {
                state.set_value(
                    &["building", "roomSlots", slot_key.as_str(), "charInstIds"],
                    Value::Array(next),
                )?;
                changed = true;
            }
        }
    }

    // 整体写入目标房间的干员列表（保留客户端给的空位 -1）。
    let list: Vec<Value> = char_inst_ids.iter().map(|id| Value::from(*id)).collect();
    if state.set_value(
        &["building", "roomSlots", room_slot_id, "charInstIds"],
        Value::Array(list),
    )? {
        changed = true;
    }

    // 训练室：同步 trainer/trainee 结构（客户端据 state 渲染训练进度）。
    if room_id == TRAINING_ROOM && char_inst_ids.len() >= 2 {
        changed |= sync_training_room(state, room_slot_id, char_inst_ids[0], char_inst_ids[1])?;
    }

    Ok(AssignOutcome {
        changed,
        reject: None,
    })
}

/// 找出「正在训练且出现在本次派驻列表里」的干员。
fn training_lock_conflict(state: &mut PlayerState, char_inst_ids: &[i64]) -> Option<i64> {
    let rooms = state.get(&["building", "rooms", TRAINING_ROOMS_FIELD])?;
    for room in rooms.as_object()?.values() {
        let trainee = room.get("trainee")?;
        let state_value = trainee.get("state").and_then(Value::as_i64).unwrap_or(0);
        if state_value != 1 {
            continue;
        }
        let inst_id = trainee
            .get("charInstId")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        if inst_id > 0 && char_inst_ids.contains(&inst_id) {
            return Some(inst_id);
        }
    }
    None
}

/// 把拥有所有权的路径段转成借用切片（set_value 只接受 &[&str]）。
fn as_path(segments: &[String]) -> Vec<&str> {
    segments.iter().map(String::as_str).collect()
}

/// 训练室换人：trainer = 列表第 1 位，trainee = 列表第 2 位（对齐参考实现）。
fn sync_training_room(
    state: &mut PlayerState,
    room_slot_id: &str,
    trainer: i64,
    trainee: i64,
) -> Result<bool, RuleError> {
    let mut changed = false;
    let path = |component: &str, field: &str| -> Vec<String> {
        vec![
            "building".to_string(),
            "rooms".to_string(),
            TRAINING_ROOMS_FIELD.to_string(),
            room_slot_id.to_string(),
            component.to_string(),
            field.to_string(),
        ]
    };
    // trainer：只有 charInstId 与 state。
    let trainer_path = path("trainer", "charInstId");
    changed |= state.set_value(
        &as_path(&trainer_path),
        Value::from(trainer),
    )?;
    let trainer_state_path = path("trainer", "state");
    changed |= state.set_value(
        &as_path(&trainer_state_path),
        Value::from(if trainer > 0 { 3 } else { 0 }),
    )?;

    // trainee：charInstId / targetSkill / speed / state（processPoint 只在新建时补 0）。
    let existing = state.get(&[
        "building",
        "rooms",
        TRAINING_ROOMS_FIELD,
        room_slot_id,
        "trainee",
    ]);
    let had_process_point = existing
        .as_ref()
        .and_then(|value| value.get("processPoint"))
        .is_some();
    for (field, value) in [
        ("charInstId", Value::from(trainee)),
        ("targetSkill", Value::from(-1)),
        ("speed", Value::from(1)),
        ("state", Value::from(if trainee > 0 { 3 } else { 0 })),
    ] {
        let field_path = path("trainee", field);
        changed |= state.set_value(&as_path(&field_path), value)?;
    }
    if !had_process_point {
        let process_path = path("trainee", "processPoint");
        changed |= state.set_value(&as_path(&process_path), Value::from(0))?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 合成存档：两个房间 + 训练室，足以覆盖派驻/清人/训练室/上限。
    const SAVE: &str = r#"{
        "status": {"nickName": "Doctor", "level": 1},
        "building": {
            "status": {},
            "chars": {
                "11": {"charId": "char_210_stward", "ap": 10, "changeScale": -55},
                "22": {"charId": "char_285_medic2", "ap": 20, "changeScale": 0},
                "33": {"charId": "char_002_amiya", "ap": 30, "changeScale": 0},
                "44": {"charId": "char_003_kalts", "ap": 40, "changeScale": 0}
            },
            "roomSlots": {
                "slot_15": {"level": 3, "state": 2, "roomId": "MANUFACTURE", "charInstIds": [11, 22, -1]},
                "slot_3": {"level": 5, "state": 2, "roomId": "DORMITORY", "charInstIds": [-1, -1, -1, -1, -1]},
                "slot_13": {"level": 3, "state": 2, "roomId": "TRAINING", "charInstIds": [-1, -1]}
            },
            "rooms": {
                "TRAINING": {
                    "slot_13": {
                        "trainee": {"charInstId": -1, "processPoint": 0, "speed": 1, "state": 0, "targetSkill": -1},
                        "trainer": {"charInstId": -1, "state": 0}
                    }
                }
            },
            "furniture": {}
        },
        "pushFlags": {"status": 0}
    }"#;

    fn state() -> PlayerState {
        PlayerState::from_save_json(SAVE.as_bytes()).expect("parse synthetic save")
    }

    fn list_values(state: &mut PlayerState, slot: &str) -> Vec<i64> {
        state
            .get(&["building", "roomSlots", slot, "charInstIds"])
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_i64)
            .collect()
    }

    fn open_pkg() -> Option<Package> {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/pkg")
            .join("7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793");
        if !dir.join("manifest.json").is_file() {
            eprintln!("skip: content package not found {}", dir.display());
            return None;
        }
        Some(Package::open(dir).expect("open package"))
    }

    #[test]
    fn assign_moves_char_and_clears_previous_room() {
        let mut state = state();
        let outcome = assign_char(&mut state, None, "slot_3", &[11, -1, -1, -1, -1]).unwrap();
        assert!(outcome.changed);
        assert_eq!(outcome.reject, None);
        // 原房间被置 -1
        assert_eq!(list_values(&mut state, "slot_15"), vec![-1, 22, -1]);
        // 目标房间整体写入
        assert_eq!(list_values(&mut state, "slot_3"), vec![11, -1, -1, -1, -1]);
    }

    #[test]
    fn same_assignment_is_not_changed() {
        let mut state = state();
        let list = [11, -1, -1, -1, -1];
        assert!(assign_char(&mut state, None, "slot_3", &list).unwrap().changed);
        // 消费掉第一次写入产生的 delta，再验证同值写入不产生新的脏增量。
        assert!(state.take_delta_json().is_some());
        let version = state.version();
        let outcome = assign_char(&mut state, None, "slot_3", &list).unwrap();
        assert!(!outcome.changed);
        assert_eq!(state.version(), version, "同值写入不应升版本");
        assert!(state.take_delta_json().is_none(), "无变化不应有 delta");
    }

    #[test]
    fn unknown_room_slot_is_noop() {
        let mut state = state();
        let outcome = assign_char(&mut state, None, "slot_99", &[11]).unwrap();
        assert!(!outcome.changed);
        assert_eq!(outcome.reject, Some(AssignReject::UnknownRoomSlot));
        assert_eq!(list_values(&mut state, "slot_15"), vec![11, 22, -1]);
    }

    #[test]
    fn over_capacity_is_rejected() {
        let Some(package) = open_pkg() else { return };
        // 制造站 L3 进驻上限 = 3（真实 building_data）
        let capacity = room_capacity(&package, "MANUFACTURE", 3).expect("capacity");
        assert_eq!(capacity, 3);
        let mut state = state();
        let outcome = assign_char(
            &mut state,
            Some(&package),
            "slot_15",
            &[11, 22, 33, 44],
        )
        .unwrap();
        assert!(!outcome.changed);
        assert_eq!(
            outcome.reject,
            Some(AssignReject::OverCapacity {
                assigned: 4,
                capacity: 3
            })
        );
        assert_eq!(list_values(&mut state, "slot_15"), vec![11, 22, -1]);
    }

    #[test]
    fn training_lock_rejects_non_training_assignment() {
        let mut state = state();
        state
            .set_value(
                &["building", "rooms", "TRAINING", "slot_13", "trainee", "state"],
                Value::from(1),
            )
            .unwrap();
        state
            .set_value(
                &["building", "rooms", "TRAINING", "slot_13", "trainee", "charInstId"],
                Value::from(33),
            )
            .unwrap();
        let outcome = assign_char(&mut state, None, "slot_3", &[33, -1, -1, -1, -1]).unwrap();
        assert!(!outcome.changed);
        assert_eq!(
            outcome.reject,
            Some(AssignReject::TrainingLocked { inst_id: 33 })
        );
        assert_eq!(list_values(&mut state, "slot_3"), vec![-1, -1, -1, -1, -1]);
    }

    #[test]
    fn training_room_syncs_trainer_and_trainee() {
        let mut state = state();
        let outcome = assign_char(&mut state, None, "slot_13", &[22, 11]).unwrap();
        assert!(outcome.changed);
        assert_eq!(
            state.get_i64(&["building", "rooms", "TRAINING", "slot_13", "trainer", "charInstId"]),
            Some(22)
        );
        assert_eq!(
            state.get_i64(&["building", "rooms", "TRAINING", "slot_13", "trainer", "state"]),
            Some(3)
        );
        assert_eq!(
            state.get_i64(&["building", "rooms", "TRAINING", "slot_13", "trainee", "charInstId"]),
            Some(11)
        );
        assert_eq!(
            state.get_i64(&["building", "rooms", "TRAINING", "slot_13", "trainee", "state"]),
            Some(3)
        );
        assert_eq!(
            state.get_i64(&["building", "rooms", "TRAINING", "slot_13", "trainee", "targetSkill"]),
            Some(-1)
        );
        assert_eq!(list_values(&mut state, "slot_13"), vec![22, 11]);
    }

    #[test]
    fn negative_one_clears_slot() {
        let mut state = state();
        // 客户端清空房间 = 传全 -1 列表
        let outcome = assign_char(&mut state, None, "slot_15", &[-1, -1, -1]).unwrap();
        assert!(outcome.changed);
        assert_eq!(list_values(&mut state, "slot_15"), vec![-1, -1, -1]);
    }

    #[test]
    fn room_capacity_reads_real_phases() {
        let Some(package) = open_pkg() else { return };
        assert_eq!(room_capacity(&package, "MANUFACTURE", 3), Some(3));
        assert_eq!(room_capacity(&package, "DORMITORY", 5), Some(5));
        assert_eq!(room_capacity(&package, "CONTROL", 5), Some(5));
        assert_eq!(room_capacity(&package, "MANUFACTURE", 9), None);
        assert_eq!(room_capacity(&package, "NOT_A_ROOM", 1), None);
    }
}
