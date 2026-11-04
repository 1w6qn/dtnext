//! 房间交互切片：/building/assignChar（干员派驻）+ /building/batchChangeWorkChar（批量换班）+
//! /building/batchRestChar（批量休息：清岗位 + 空床/满心情腾床安排需休息干员）+
//! /building/useOnePresetQueue（使用推荐预设队列：自动挑心情比例最高的一组并应用）。
//!
//! assignChar（chars.ts:660）语义：
//! - 未知房间槽位：不写状态、返回 UnknownRoomSlot（参考实现静默 no-op 并告警）；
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
/// 宿舍（「患难之交」心情互换只在宿舍换班时触发）。
pub const DORMITORY_ROOM: &str = "DORMITORY";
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

    // 宿舍「患难之交」：满心情进驻者与前一位互换心情（官方在换班后、重算档位前做）。
    if room_id == DORMITORY_ROOM {
        changed |= crate::mood::apply_dorm_mood_exchange(state, package, room_slot_id)? > 0;
    }

    // 换班后立即重算心情档位（官方客户端不等下一次 sync）。
    crate::mood::recompute_char_scales(state, package)?;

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

// ==================== 批量换班（/building/batchChangeWorkChar） ====================
//
// 语义对齐 DoctorateTs app/game/modules/building/logic/chars.ts:848 batchChangeWorkChar：
// - 显式请求（roomSlotId + charInstIdList）：只改指定房间（清掉这些干员在其它房间的占用后整体写入）；
// - 只有 roomSlotId：对该房间应用"预设队列里心情比例最高的一组"；
// - 空体（官方客户端"换班"按钮）= 全局自动模式：遍历所有 roomSlots，有预设队列的房间各自应用
//   心情比例最高的一组；没有队列的房间跳过。
// 心情比例 = clamp(ap / FULL_AP, 0, 1) 的平均值（参考实现按平均值比较，不是总和）；
// 排除训练位干员（trainer/trainee）与涣散（ap <= 0）的组；平手取队列序号靠前者。
//
// 与参考实现的差异（记录在案）：
// - 参考实现用 draft.building.roomSlots 的对象插入顺序遍历；这里按键名排序，保证回放确定性；
// - 参考实现会 pushMessage("buildingBatchChangeWorkChar", {num})（num=变化干员数）供 syncPushMessage 拉取；
//   本项目 pushMessage 队列尚未实现，num 只写进 tracing 日志；
// - 参考实现在换班后调用 _recomputeCharScales 重算心情档位；本切片未实现（依赖 buff 系统）；
// - 显式请求未知槽位：参考实现会因访问 undefined.charInstIds 抛错（500），这里按 no-op 空 delta 处理；
// - 显式请求不做进驻上限校验（参考实现的 batchChangeWorkChar 也不校验，容量只由 assignChar 管）。

/// 心情满值（与 accrue::MAX_CHAR_AP 同值，单位 AP）。
pub const FULL_AP: i64 = 8_640_000;

/// 一次批量换班的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchOutcome {
    /// 排班实际变化的干员数（按槽位逐位比较，缺位与 -1 等价）。
    pub changed_count: usize,
    /// 发生变化的 roomSlotId（按处理顺序）。
    pub changed_slots: Vec<String>,
    /// 是否空体全局自动模式。
    pub auto: bool,
}

/// 批量换班：显式列表 / 单房间自动 / 空体全局自动。
pub fn batch_change_work_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: Option<&str>,
    char_inst_ids: Option<&[i64]>,
) -> Result<BatchOutcome, RuleError> {
    let slots = room_slots(state);
    let mut targets: Vec<(String, Vec<i64>)> = Vec::new();
    match (room_slot_id, char_inst_ids) {
        (None, _) => {
            // 空体全局自动：所有房间，按槽位名排序保证确定性。
            let mut keys: Vec<String> = slots.keys().cloned().collect();
            keys.sort();
            let training = training_inst_ids(state);
            for sid in keys {
                if let Some(group) = pick_highest_ap_preset(state, &sid, &training) {
                    targets.push((sid, group));
                }
            }
        }
        (Some(sid), Some(list)) => {
            if slots.contains_key(sid) {
                targets.push((sid.to_string(), list.to_vec()));
            } else {
                tracing::warn!(slot = sid, "batchChangeWorkChar: unknown room slot");
            }
        }
        (Some(sid), None) => {
            let training = training_inst_ids(state);
            match pick_highest_ap_preset(state, sid, &training) {
                Some(group) => targets.push((sid.to_string(), group)),
                None => tracing::debug!(slot = sid, "batchChangeWorkChar: room has no preset queue"),
            }
        }
    }

    let mut outcome = BatchOutcome {
        auto: room_slot_id.is_none(),
        ..BatchOutcome::default()
    };
    for (sid, target) in targets {
        // 记录处理前的排班（用于统计变化干员数）。
        let before: Vec<serde_json::Value> = state
            .get(&["building", "roomSlots", sid.as_str(), "charInstIds"])
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        // 先把这些干员从其它房间清成 -1（目标房间随后整体覆盖）。
        let wanted: HashSet<i64> = target.iter().copied().filter(|id| *id > 0).collect();
        let current_slots = room_slots(state);
        for other in current_slots.keys() {
            if other == &sid {
                continue;
            }
            clear_ids_from_slot(state, other, &wanted)?;
        }
        // 整体写入目标房间（-1 空位原样保留，数组顺序即客户端顺序）。
        let list: Vec<serde_json::Value> = target.iter().map(|id| serde_json::Value::from(*id)).collect();
        state.set_value(
            &["building", "roomSlots", sid.as_str(), "charInstIds"],
            serde_json::Value::Array(list),
        )?;
        let changed = positional_changes(&before, &target);
        if changed > 0 {
            outcome.changed_count += changed;
            outcome.changed_slots.push(sid);
        }
    }
    crate::mood::recompute_char_scales(state, package)?;
    Ok(outcome)
}

/// 当前 roomSlots 快照（键 → 槽位对象）。
fn room_slots(state: &mut PlayerState) -> serde_json::Map<String, serde_json::Value> {
    state
        .get(&["building", "roomSlots"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

/// 把 wanted 里的干员从某个房间槽位置成 -1。返回是否发生变化。
fn clear_ids_from_slot(
    state: &mut PlayerState,
    room_slot_id: &str,
    wanted: &HashSet<i64>,
) -> Result<bool, RuleError> {
    if wanted.is_empty() {
        return Ok(false);
    }
    let Some(ids) = state
        .get(&["building", "roomSlots", room_slot_id, "charInstIds"])
        .and_then(|value| value.as_array().cloned())
    else {
        return Ok(false);
    };
    let mut next = Vec::with_capacity(ids.len());
    let mut changed = false;
    for id in &ids {
        if let Some(n) = id.as_i64() {
            if wanted.contains(&n) {
                next.push(serde_json::Value::from(-1));
                changed = true;
                continue;
            }
        }
        next.push(id.clone());
    }
    if changed {
        state.set_value(
            &["building", "roomSlots", room_slot_id, "charInstIds"],
            serde_json::Value::Array(next),
        )?;
    }
    Ok(changed)
}

/// 逐位比较排班：缺位与 -1 等价（对齐参考实现 changedCount 口径）。
fn positional_changes(before: &[serde_json::Value], after: &[i64]) -> usize {
    let len = before.len().max(after.len());
    (0..len)
        .filter(|index| {
            let old = before
                .get(*index)
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let new = after.get(*index).copied().unwrap_or(-1);
            old != new
        })
        .count()
}

/// 训练位干员（trainer/trainee）集合：自动换班不能把他们拉走。
fn training_inst_ids(state: &mut PlayerState) -> HashSet<i64> {
    let mut ids = HashSet::new();
    let Some(rooms) = state
        .get(&["building", "rooms", TRAINING_ROOMS_FIELD])
        .and_then(|value| value.as_object().cloned())
    else {
        return ids;
    };
    for room in rooms.values() {
        for role in ["trainer", "trainee"] {
            if let Some(inst_id) = room
                .get(role)
                .and_then(|entry| entry.get("charInstId"))
                .and_then(serde_json::Value::as_i64)
            {
                if inst_id > 0 {
                    ids.insert(inst_id);
                }
            }
        }
    }
    ids
}

/// 房间预设队列里"心情比例最高"的一组；没有队列 / 全被排除时返回 None。
fn pick_highest_ap_preset(
    state: &mut PlayerState,
    room_slot_id: &str,
    training: &HashSet<i64>,
) -> Option<Vec<i64>> {
    let room_id = state
        .get(&["building", "roomSlots", room_slot_id, "roomId"])
        .and_then(|value| value.as_str().map(str::to_string))?;
    let queue = state
        .get(&["building", "rooms", room_id.as_str(), room_slot_id, "presetQueue"])
        .and_then(|value| value.as_array().cloned())?;
    let mut best: Option<Vec<i64>> = None;
    let mut best_ratio = -1.0_f64;
    for group in &queue {
        let Some(values) = group.as_array() else {
            continue;
        };
        let members: Vec<i64> = values
            .iter()
            .filter_map(serde_json::Value::as_i64)
            .filter(|id| *id > 0)
            .collect();
        if members.is_empty() {
            continue;
        }
        if members.iter().any(|id| training.contains(id)) {
            continue;
        }
        let mut sum = 0.0_f64;
        let mut dispersed = false;
        for inst_id in &members {
            match char_ap(state, *inst_id) {
                Some(ap) if ap > 0 => {
                    sum += (ap as f64 / FULL_AP as f64).min(1.0);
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
            best = Some(
                values
                    .iter()
                    .filter_map(serde_json::Value::as_i64)
                    .collect(),
            );
        }
    }
    best
}

/// 干员心情 AP（building.chars[instId].ap）；无记录返回 None。
fn char_ap(state: &mut PlayerState, inst_id: i64) -> Option<i64> {
    let inst = inst_id.to_string();
    state
        .get(&["building", "chars", inst.as_str(), "ap"])
        .and_then(|value| value.as_i64())
}

// ==================== 批量休息（/building/batchRestChar） ====================
//
// 语义对齐 DoctorateTs app/game/modules/building/logic/chars.ts:914 batchRestChar 与 :956 _fillDormEmptySlots：
// - 请求体可选 charInstIdList/charInstIds/list：把这些干员从**所有**房间的 charInstIds 置 -1
//   （参考实现按 includes 判断，同一个干员占了几个位置就清几个位置）；
// - 随后把「不在任何房间、且心情(ap) == 0」的干员安排进宿舍床位：宿舍按 charInstIds 长度降序
//   （同长按槽位名升序，保证回放确定性），先填 <= 0 的空床；床位被「满心情干员」占用时，若该宿舍未锁定
//   （building.presetQueues[slot].locked != true）则让位（腾床），锁定宿舍只填空床、不赶人；
// - 参考实现末尾调用 _recomputeCharScales 重算心情档位（依赖 buff 系统，本切片未实现，见模块文档）；
// - pushMessage("buildingBatchRestChar", {num})（num = 实际休息人数）只写 tracing 日志（push 队列未实现）。

/// 一次批量休息的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestOutcome {
    /// 被从岗位上清下来的占位数（同一干员占多个位置会多次计数）。
    pub removed: usize,
    /// 被安排进宿舍床位的干员数（含满心情让位后的重新入住）。
    pub filled: usize,
    /// 是否发生了任何状态变化。
    pub changed: bool,
}

/// 批量休息：清空指定干员的岗位 → 用空床安排「不在房间且 AP 为 0」的干员入住宿舍。
pub fn batch_rest_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_ids: Option<&[i64]>,
) -> Result<RestOutcome, RuleError> {
    let mut outcome = RestOutcome::default();

    // 1) 显式列表：把这些人从所有房间清成 -1。
    if let Some(list) = char_inst_ids {
        let wanted: HashSet<i64> = list.iter().copied().filter(|id| *id > 0).collect();
        if !wanted.is_empty() {
            let mut keys: Vec<String> = room_slots(state).keys().cloned().collect();
            keys.sort();
            for sid in keys {
                let Some(array) = state
                    .get(&["building", "roomSlots", sid.as_str(), "charInstIds"])
                    .and_then(|value| value.as_array().cloned())
                else {
                    continue;
                };
                let mut changed = false;
                let mut next: Vec<Value> = Vec::with_capacity(array.len());
                for entry in &array {
                    let id = entry.as_i64().unwrap_or(-1);
                    if id > 0 && wanted.contains(&id) {
                        outcome.removed += 1;
                        changed = true;
                        next.push(Value::from(-1));
                    } else {
                        next.push(entry.clone());
                    }
                }
                if changed {
                    state.set_value(
                        &["building", "roomSlots", sid.as_str(), "charInstIds"],
                        Value::Array(next),
                    )?;
                }
            }
        }
    }

    // 2) 自动补宿舍：候选 = 不在任何房间 且 ap == 0 的干员（按 instId 升序，确定性）。
    let slots = room_slots(state);
    let mut occupied: HashSet<i64> = HashSet::new();
    for slot in slots.values() {
        if let Some(array) = slot.get("charInstIds").and_then(Value::as_array) {
            for entry in array {
                if let Some(id) = entry.as_i64() {
                    if id > 0 {
                        occupied.insert(id);
                    }
                }
            }
        }
    }
    let chars = state
        .get(&["building", "chars"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let mut candidates: Vec<i64> = chars
        .iter()
        .filter_map(|(key, entry)| {
            let inst_id: i64 = key.parse().ok()?;
            if occupied.contains(&inst_id) {
                return None;
            }
            let ap = entry.get("ap").and_then(Value::as_i64).unwrap_or(0);
            (ap == 0).then_some(inst_id)
        })
        .collect();
    candidates.sort_unstable();

    if !candidates.is_empty() {
        let mut dorms: Vec<(String, Vec<i64>)> = slots
            .iter()
            .filter(|(_, slot)| slot.get("roomId").and_then(Value::as_str) == Some("DORMITORY"))
            .map(|(sid, slot)| {
                let ids = slot
                    .get("charInstIds")
                    .and_then(Value::as_array)
                    .map(|array| array.iter().map(|entry| entry.as_i64().unwrap_or(-1)).collect())
                    .unwrap_or_default();
                (sid.clone(), ids)
            })
            .collect();
        dorms.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));

        let mut cursor = 0usize;
        for (sid, ids) in dorms {
            if cursor >= candidates.len() {
                break;
            }
            let locked = preset_queue_locked(state, &sid);
            let mut next = ids.clone();
            let mut changed = false;
            for index in 0..next.len() {
                if cursor >= candidates.len() {
                    break;
                }
                if next[index] <= 0 {
                    next[index] = candidates[cursor];
                    cursor += 1;
                    outcome.filled += 1;
                    changed = true;
                    continue;
                }
                if locked {
                    continue;
                }
                if char_ap(state, next[index]).unwrap_or(0) >= FULL_AP {
                    next[index] = candidates[cursor];
                    cursor += 1;
                    outcome.filled += 1;
                    changed = true;
                }
            }
            if changed {
                let list: Vec<Value> = next.iter().map(|id| Value::from(*id)).collect();
                state.set_value(
                    &["building", "roomSlots", sid.as_str(), "charInstIds"],
                    Value::Array(list),
                )?;
            }
        }
    }

    outcome.changed = outcome.removed > 0 || outcome.filled > 0;
    crate::mood::recompute_char_scales(state, package)?;
    Ok(outcome)
}

/// 宿舍是否被锁定（building.presetQueues[slotId].locked == true，私服扩展字段）。
fn preset_queue_locked(state: &mut PlayerState, room_slot_id: &str) -> bool {
    state
        .get(&["building", "presetQueues", room_slot_id, "locked"])
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

#[cfg(test)]
mod batch_tests {
    use super::*;

    /// 合成存档：两个制造站（各有预设队列）+ 不发点的电站 + 训练位。
    /// ap 值：11=满心情、22=半心情、44≈0、33=0（涣散）、55=满心情但在训练位。
    const SAVE: &str = r#"{
        "status": {"nickName": "Doctor", "level": 1},
        "building": {
            "status": {},
            "chars": {
                "11": {"charId": "char_210_stward", "ap": 8640000, "changeScale": -55},
                "22": {"charId": "char_285_medic2", "ap": 4320000, "changeScale": 0},
                "33": {"charId": "char_002_amiya", "ap": 0, "changeScale": 0},
                "44": {"charId": "char_003_kalts", "ap": 100, "changeScale": 0},
                "55": {"charId": "char_017_huang", "ap": 8640000, "changeScale": 0}
            },
            "roomSlots": {
                "slot_15": {"level": 3, "state": 2, "roomId": "MANUFACTURE", "charInstIds": [22, 44, -1]},
                "slot_25": {"level": 3, "state": 2, "roomId": "MANUFACTURE", "charInstIds": [11, -1, -1]},
                "slot_26": {"level": 3, "state": 2, "roomId": "POWER", "charInstIds": [-1]},
                "slot_13": {"level": 3, "state": 2, "roomId": "TRAINING", "charInstIds": [55, -1]}
            },
            "rooms": {
                "MANUFACTURE": {
                    "slot_15": {"presetQueue": [[11, 22, -1], [44, -1, -1]]},
                    "slot_25": {"presetQueue": [[11, 44, -1]]}
                },
                "POWER": {
                    "slot_26": {"presetQueue": [[33, -1]]}
                },
                "TRAINING": {
                    "slot_13": {
                        "trainee": {"charInstId": 55, "processPoint": 0, "speed": 1, "state": 2, "targetSkill": -1},
                        "trainer": {"charInstId": -1, "state": 0}
                    }
                }
            },
            "furniture": {}
        },
        "pushFlags": {"status": 0}
    }"#;

    fn new_state() -> PlayerState {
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

    #[test]
    fn explicit_list_clears_other_rooms_and_counts_positions() {
        let mut state = new_state();
        let outcome =
            batch_change_work_char(&mut state, None, Some("slot_15"), Some(&[11, 22, -1])).unwrap();
        assert!(!outcome.auto);
        assert_eq!(outcome.changed_slots, vec!["slot_15".to_string()]);
        // 22 和 44 被 11/22 替换：位置 0、1 变化，位置 2 的 -1 不变。
        assert_eq!(outcome.changed_count, 2);
        assert_eq!(list_values(&mut state, "slot_15"), vec![11, 22, -1]);
        // 11 原本在 slot_25，被清成 -1。
        assert_eq!(list_values(&mut state, "slot_25"), vec![-1, -1, -1]);
    }

    #[test]
    fn auto_picks_group_with_highest_ap_ratio() {
        let mut state = new_state();
        // [11,22,-1] 平均比例 (1.0+0.5)/2=0.75，[44,-1,-1] 约 0.00001 → 选第一组。
        let outcome = batch_change_work_char(&mut state, None, Some("slot_15"), None).unwrap();
        assert!(!outcome.auto);
        assert_eq!(list_values(&mut state, "slot_15"), vec![11, 22, -1]);
        assert_eq!(list_values(&mut state, "slot_25"), vec![-1, -1, -1]);
    }

    #[test]
    fn auto_skips_dispersed_and_training_groups() {
        let mut state = new_state();
        // POWER 队列唯一一组含涣散干员 33（ap=0）→ 跳过，状态不动。
        let outcome = batch_change_work_char(&mut state, None, Some("slot_26"), None).unwrap();
        assert_eq!(outcome.changed_count, 0);
        assert!(outcome.changed_slots.is_empty());

        // 把训练位的 55 放进 slot_15 队列第一组 → 该组因训练锁被跳过，退到第二组。
        let mut state = new_state();
        state
            .set_value(
                &["building", "rooms", "MANUFACTURE", "slot_15", "presetQueue"],
                serde_json::json!([[55, 22, -1], [44, -1, -1]]),
            )
            .unwrap();
        let outcome = batch_change_work_char(&mut state, None, Some("slot_15"), None).unwrap();
        assert_eq!(outcome.changed_slots, vec!["slot_15".to_string()]);
        assert_eq!(list_values(&mut state, "slot_15"), vec![44, -1, -1]);
    }

    #[test]
    fn empty_body_rotates_all_queued_rooms_sequentially() {
        let mut state = new_state();
        let outcome = batch_change_work_char(&mut state, None, None, None).unwrap();
        assert!(outcome.auto);
        // 按键名排序：slot_15 → slot_25 → slot_26（POWER 因涣散跳过）。
        assert_eq!(
            outcome.changed_slots,
            vec!["slot_15".to_string(), "slot_25".to_string()]
        );
        // slot_15 先写 [11,22,-1]（把 11 从 slot_25 清掉），随后 slot_25 写 [11,44,-1]
        // （把 11 又从 slot_15 清掉），最终 slot_15 的 11 变 -1。
        assert_eq!(list_values(&mut state, "slot_15"), vec![-1, 22, -1]);
        assert_eq!(list_values(&mut state, "slot_25"), vec![11, 44, -1]);
        // 逐位变化：slot_15 2 处（22→11、44→22），slot_25 2 处（-1→11、-1→44）。
        assert_eq!(outcome.changed_count, 4);
    }

    #[test]
    fn unknown_slot_is_noop() {
        let mut state = new_state();
        let outcome =
            batch_change_work_char(&mut state, None, Some("slot_99"), Some(&[11])).unwrap();
        assert_eq!(outcome.changed_count, 0);
        assert!(outcome.changed_slots.is_empty());
        assert!(
            state.take_delta_json().is_none(),
            "no-op must not dirty state"
        );
        assert_eq!(list_values(&mut state, "slot_15"), vec![22, 44, -1]);
    }

    #[test]
    fn repeated_explicit_batch_is_idempotent() {
        let mut state = new_state();
        let first =
            batch_change_work_char(&mut state, None, Some("slot_15"), Some(&[11, 22, -1])).unwrap();
        assert_eq!(first.changed_count, 2);
        assert!(state.take_delta_json().is_some());
        let second =
            batch_change_work_char(&mut state, None, Some("slot_15"), Some(&[11, 22, -1])).unwrap();
        assert_eq!(second.changed_count, 0);
        assert!(second.changed_slots.is_empty());
        assert!(
            state.take_delta_json().is_none(),
            "repeat must not dirty state"
        );
    }

    #[test]
    fn only_room_slot_without_queue_is_noop() {
        let mut state = new_state();
        // 训练室没有 presetQueue → 自动换班跳过。
        let outcome = batch_change_work_char(&mut state, None, Some("slot_13"), None).unwrap();
        assert_eq!(outcome.changed_count, 0);
        assert_eq!(list_values(&mut state, "slot_13"), vec![55, -1]);
    }
}

// ==================== 批量休息单测 ====================
#[cfg(test)]
mod rest_tests {
    use super::*;

    /// 合成存档：一个制造站（占 4 号）、两间宿舍（slot_2 有一名满心情干员、slot_3 全空），
    /// 另有 1 号与 3 号干员不在任何房间且 ap == 0（可被安排休息）。
    const SAVE: &str = r#"{
        "status": {"nickName": "Doctor", "level": 1},
        "building": {
            "status": {},
            "chars": {
                "1": {"charId": "char_002_amiya", "ap": 0, "changeScale": 0},
                "2": {"charId": "char_210_stward", "ap": 8640000, "changeScale": 0},
                "3": {"charId": "char_285_medic2", "ap": 0, "changeScale": 0},
                "4": {"charId": "char_003_kalts", "ap": 500, "changeScale": -55},
                "5": {"charId": "char_017_huang", "ap": 8640000, "changeScale": 0}
            },
            "roomSlots": {
                "slot_15": {"level": 3, "state": 2, "roomId": "MANUFACTURE", "charInstIds": [4, -1, -1]},
                "slot_2": {"level": 1, "state": 2, "roomId": "DORMITORY", "charInstIds": [2, -1]},
                "slot_3": {"level": 1, "state": 2, "roomId": "DORMITORY", "charInstIds": []}
            },
            "rooms": {},
            "furniture": {}
        },
        "pushFlags": {"status": 0}
    }"#;

    fn new_state() -> PlayerState {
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

    #[test]
    fn explicit_list_clears_rooms_and_fills_dorm() {
        let mut state = new_state();
        let outcome = batch_rest_char(&mut state, None, Some(&[4])).unwrap();
        assert_eq!(outcome.removed, 1, "4 号从制造站清下");
        assert_eq!(outcome.filled, 2, "两个候选按 instId 升序入住");
        assert!(outcome.changed);
        assert_eq!(list_values(&mut state, "slot_15"), vec![-1, -1, -1]);
        // slot_2 优先（长度 2 > 0）：满心情的 2 号让位给 1 号，空床给 3 号。
        assert_eq!(list_values(&mut state, "slot_2"), vec![1, 3]);
        assert_eq!(list_values(&mut state, "slot_3"), Vec::<i64>::new());
    }

    #[test]
    fn locked_dorm_keeps_full_mood_char_but_fills_empty_beds() {
        let mut state = new_state();
        // 注意：set_value 传 Object 会落成不透明 Raw（子树读不进来），所以按字段写。
        state
            .set_value(
                &["building", "presetQueues", "slot_2", "locked"],
                Value::Bool(true),
            )
            .unwrap();
        let outcome = batch_rest_char(&mut state, None, None).unwrap();
        // 锁定宿舍不赶人，但空床仍然可以入住。
        assert_eq!(list_values(&mut state, "slot_2"), vec![2, 1]);
        assert_eq!(list_values(&mut state, "slot_3"), Vec::<i64>::new());
        assert_eq!(outcome.filled, 1);
        assert_eq!(outcome.removed, 0);
    }

    #[test]
    fn empty_body_fills_empty_beds_only() {
        let mut state = new_state();
        let outcome = batch_rest_char(&mut state, None, None).unwrap();
        assert_eq!(outcome.removed, 0);
        // 未锁定时满心情的 2 号让位；两个候选（1、3）都进 slot_2。
        assert_eq!(!outcome.changed, false);
        assert_eq!(list_values(&mut state, "slot_2"), vec![1, 3]);
        assert_eq!(outcome.filled, 2);
    }

    #[test]
    fn second_call_is_idempotent() {
        let mut state = new_state();
        batch_rest_char(&mut state, None, Some(&[4])).unwrap();
        let before = list_values(&mut state, "slot_2");
        let outcome = batch_rest_char(&mut state, None, Some(&[4])).unwrap();
        assert_eq!(outcome.changed, false);
        assert_eq!(outcome.removed, 0);
        assert_eq!(outcome.filled, 0);
        assert_eq!(list_values(&mut state, "slot_2"), before);
    }

    #[test]
    fn dorm_with_more_beds_is_filled_first() {
        let mut state = new_state();
        // 再加一间 3 床宿舍，空床更多 → 应优先被填。
        state
            .set_value(
                &["building", "roomSlots", "slot_9", "roomId"],
                Value::from("DORMITORY"),
            )
            .unwrap();
        state
            .set_value(&["building", "roomSlots", "slot_9", "level"], Value::from(1))
            .unwrap();
        state
            .set_value(&["building", "roomSlots", "slot_9", "charInstIds"], serde_json::json!([-1, -1, -1]))
            .unwrap();
        let outcome = batch_rest_char(&mut state, None, None).unwrap();
        assert_eq!(outcome.filled, 2);
        assert_eq!(list_values(&mut state, "slot_9"), vec![1, 3, -1]);
        // slot_2 保持原样（满心情干员没有被赶走，因为候选已经用完）。
        assert_eq!(list_values(&mut state, "slot_2"), vec![2, -1]);
    }

    #[test]
    fn no_candidates_and_no_list_is_noop() {
        let mut state = new_state();
        // 所有干员都在房间里或有心情 → 没有候选。
        state
            .set_value(
                &["building", "chars", "1", "ap"],
                Value::from(8_640_000),
            )
            .unwrap();
        state
            .set_value(
                &["building", "chars", "3", "ap"],
                Value::from(100),
            )
            .unwrap();
        let outcome = batch_rest_char(&mut state, None, None).unwrap();
        assert_eq!(outcome.changed, false);
        assert_eq!(outcome.filled, 0);
    }

    #[test]
    fn unknown_list_ids_are_ignored() {
        let mut state = new_state();
        let outcome = batch_rest_char(&mut state, None, Some(&[999, -1, 0])).unwrap();
        assert_eq!(outcome.removed, 0);
        // 没人离岗，但空床仍会补人（候选 1、3）——与参考实现一致（_fillDormEmptySlots 无条件执行）。
        assert_eq!(outcome.filled, 2);
        assert_eq!(list_values(&mut state, "slot_15"), vec![4, -1, -1]);
    }
}

// ==================== 使用推荐预设队列（/building/useOnePresetQueue） ====================
//
// 语义对齐 DoctorateTs app/game/modules/building/logic/misc.ts:178 useOnePresetQueue：
// - slotId 缺失 / 未知槽位 / 房间不是带 presetQueue 的类型 / 队列为空 → no-op（200/202 + 空 delta）；
// - 用 _pickHighestApPreset 的规则（chars.ts:800）挑该房间预设队列里「平均心情比例」最高的一组：
//   排除含训练位干员（trainer/trainee）的组、排除含涣散（ap<=0）干员的组、平手取先出现组；
// - 把这组干员从**其它**房间的 charInstIds 置 -1，然后整体写入目标房间；
// - 参考实现末尾调用 _recomputeCharScales（依赖 buff 系统，未实现，见模块文档）与 202 响应。

/// 一次「使用推荐预设队列」的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsePresetOutcome {
    /// 是否真的应用了一组预设（no-op 时为 false）。
    pub applied: bool,
    /// 被应用的干员组（逐位，含 -1 空位；no-op 时为空）。
    pub char_inst_ids: Vec<i64>,
}

/// 应用房间预设队列里心情比例最高的一组（自动换班）。
pub fn use_one_preset_queue(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
) -> Result<UsePresetOutcome, RuleError> {
    let training = training_inst_ids(state);
    let Some(group) = pick_highest_ap_preset(state, room_slot_id, &training) else {
        tracing::info!(
            slot = room_slot_id,
            "useOnePresetQueue: no applicable preset group; no-op"
        );
        return Ok(UsePresetOutcome::default());
    };
    let wanted: HashSet<i64> = group.iter().copied().filter(|id| *id > 0).collect();
    // 先把这个组里的干员从其它房间清位（键名排序，回放确定性）。
    let slots = room_slots(state);
    let mut slot_ids: Vec<String> = slots.keys().cloned().collect();
    slot_ids.sort();
    for slot_id in &slot_ids {
        if slot_id == room_slot_id {
            continue;
        }
        clear_ids_from_slot(state, slot_id, &wanted)?;
    }
    // 再整体写入目标房间（同值 set_value 不会标脏）。
    state.set_value(
        &["building", "roomSlots", room_slot_id, "charInstIds"],
        serde_json::Value::Array(group.iter().copied().map(serde_json::Value::from).collect()),
    )?;
    tracing::info!(
        slot = room_slot_id,
        chars = ?group,
        "useOnePresetQueue applied"
    );
    crate::mood::recompute_char_scales(state, package)?;

    Ok(UsePresetOutcome {
        applied: true,
        char_inst_ids: group,
    })
}

#[cfg(test)]
mod preset_tests {
    use super::*;

    /// 合成存档：两个制造站（各有预设队列）+ 一个空队列电站 + 训练位。
    /// ap：11=满、22=半、33=0（涣散）、44≈0、55=满心情但在训练位。
    const SAVE: &str = r#"{
        "status": {"nickName": "Doctor", "level": 1},
        "building": {
            "status": {},
            "chars": {
                "11": {"charId": "char_210_stward", "ap": 8640000, "changeScale": -55},
                "22": {"charId": "char_285_medic2", "ap": 4320000, "changeScale": 0},
                "33": {"charId": "char_002_amiya", "ap": 0, "changeScale": 0},
                "44": {"charId": "char_003_kalts", "ap": 100, "changeScale": 0},
                "55": {"charId": "char_017_huang", "ap": 8640000, "changeScale": 0}
            },
            "roomSlots": {
                "slot_15": {"level": 3, "state": 2, "roomId": "MANUFACTURE", "charInstIds": [22, -1, -1]},
                "slot_25": {"level": 3, "state": 2, "roomId": "MANUFACTURE", "charInstIds": [-1, -1, -1]},
                "slot_26": {"level": 3, "state": 2, "roomId": "POWER", "charInstIds": [-1]},
                "slot_13": {"level": 3, "state": 2, "roomId": "TRAINING", "charInstIds": [55, -1]}
            },
            "rooms": {
                "MANUFACTURE": {
                    "slot_15": {"presetQueue": [[11, 22, -1], [44, -1, -1]]},
                    "slot_25": {"presetQueue": [[55, -1, -1], [33, -1, -1], [22, -1, -1]]}
                },
                "POWER": {"slot_26": {"presetQueue": []}},
                "TRAINING": {
                    "slot_13": {
                        "trainee": {"charInstId": 55, "processPoint": 0, "speed": 1, "state": 2, "targetSkill": -1},
                        "trainer": {"charInstId": -1, "state": 0}
                    }
                }
            },
            "furniture": {}
        },
        "pushFlags": {"status": 0}
    }"#;

    fn new_state() -> PlayerState {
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

    #[test]
    fn picks_highest_ratio_group_and_applies_it() {
        let mut state = new_state();
        let outcome = use_one_preset_queue(&mut state, None, "slot_15").unwrap();
        assert!(outcome.applied);
        assert_eq!(outcome.char_inst_ids, vec![11, 22, -1]);
        assert_eq!(list_values(&mut state, "slot_15"), vec![11, 22, -1]);
    }

    #[test]
    fn skips_training_and_dispersed_groups() {
        let mut state = new_state();
        // [55,...] 含训练位干员、[33,...] 含涣散（ap=0）→ 只剩 [22,...]。
        let outcome = use_one_preset_queue(&mut state, None, "slot_25").unwrap();
        assert!(outcome.applied);
        assert_eq!(outcome.char_inst_ids, vec![22, -1, -1]);
        assert_eq!(list_values(&mut state, "slot_25"), vec![22, -1, -1]);
        // 22 从 slot_15 被清位。
        assert_eq!(list_values(&mut state, "slot_15"), vec![-1, -1, -1]);
    }

    #[test]
    fn unknown_slot_or_empty_queue_is_noop() {
        let mut state = new_state();
        assert!(!use_one_preset_queue(&mut state, None, "slot_99").unwrap().applied);
        assert!(!use_one_preset_queue(&mut state, None, "slot_26").unwrap().applied);
        // 没有脏路径时 take_delta_json 返回 None（分片层把它渲染成空 delta）。
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn repeated_use_is_idempotent() {
        let mut state = new_state();
        let first = use_one_preset_queue(&mut state, None, "slot_25").unwrap();
        assert!(first.applied);
        let delta = state.take_delta_json().expect("first call writes a delta");
        assert!(delta.contains("charInstIds"));
        let second = use_one_preset_queue(&mut state, None, "slot_25").unwrap();
        assert!(second.applied, "参考实现无条件应用（同值写入不产生脏路径）");
        assert!(
            state.take_delta_json().is_none(),
            "同值再应用不应产生路径 delta"
        );
    }
}


// ==================== 预设队列增删改（/building/addPresetQueue、/deletePresetQueue、/editPresetQueue） ====================
//
// 语义对齐 DoctorateTs app/game/modules/building/logic/misc.ts:79 addPresetQueue /
// :103 deletePresetQueue / :123 editPresetQueue：
// - slotId 取 slotId ?? roomSlotId（缺省即 no-op）；槽位不存在、或 rooms[roomType][slotId]
//   对象不存在时 no-op（参考实现 _roomPresetQueue 返回 null，不会顺手创建房间对象）；
// - add：把当前排班整组追加为新队列（请求体可显式给 charInstIdList 覆盖）；
// - delete：默认 index = 0，越界 no-op；
// - edit：必须带 queue（兼容 charInstIdList），默认 index = 0，越界 no-op；
// - 官方线格式 room.presetQueue 只有干员组数组，没有名称/锁定；参考实现的名称/锁定是私服扩展
//   （building.presetQueues[slot].name/locked），本切片不实现；末尾 _recomputeCharScales 同样未实现；
// - 三条端点均返回 200 + playerDataDelta（routes.ts:553-574 用 res.send，不是 202）。

/// 一次预设队列增删改的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresetQueueOutcome {
    /// 槽位/房间对象/参数都合法、操作确实执行（越界索引算未执行）。
    pub applied: bool,
    /// 队列内容真的变了（同值写入不标脏，delta 里不会出现该分区）。
    pub changed: bool,
    /// 操作后的队列长度。
    pub queue_len: usize,
}

/// 追加一个预设队列（/building/addPresetQueue）。
pub fn add_preset_queue(
    state: &mut PlayerState,
    room_slot_id: &str,
    char_inst_ids: Option<&[i64]>,
) -> Result<PresetQueueOutcome, RuleError> {
    let Some(room_type) = preset_room_type(state, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let Some(mut groups) = read_preset_queue(state, &room_type, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let ids: Vec<i64> = match char_inst_ids {
        Some(list) => list.to_vec(),
        None => current_assignment(state, room_slot_id),
    };
    let old = groups.clone();
    groups.push(ids_to_json(&ids));
    let changed = write_preset_queue(state, &room_type, room_slot_id, &old, &groups)?;
    Ok(PresetQueueOutcome {
        applied: true,
        changed,
        queue_len: groups.len(),
    })
}

/// 删除指定下标的预设队列（/building/deletePresetQueue）。
pub fn delete_preset_queue(
    state: &mut PlayerState,
    room_slot_id: &str,
    index: Option<i64>,
) -> Result<PresetQueueOutcome, RuleError> {
    let Some(room_type) = preset_room_type(state, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let Some(mut groups) = read_preset_queue(state, &room_type, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let idx = index.unwrap_or(0);
    let len = groups.len();
    if idx < 0 || idx as usize >= len {
        return Ok(PresetQueueOutcome {
            applied: false,
            changed: false,
            queue_len: len,
        });
    }
    let old = groups.clone();
    groups.remove(idx as usize);
    let changed = write_preset_queue(state, &room_type, room_slot_id, &old, &groups)?;
    Ok(PresetQueueOutcome {
        applied: true,
        changed,
        queue_len: groups.len(),
    })
}

/// 覆盖指定下标的预设队列（/building/editPresetQueue）。
pub fn edit_preset_queue(
    state: &mut PlayerState,
    room_slot_id: &str,
    index: Option<i64>,
    queue: Option<&[i64]>,
) -> Result<PresetQueueOutcome, RuleError> {
    let Some(list) = queue else {
        return Ok(PresetQueueOutcome::default());
    };
    let Some(room_type) = preset_room_type(state, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let Some(mut groups) = read_preset_queue(state, &room_type, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let idx = index.unwrap_or(0);
    let len = groups.len();
    if idx < 0 || idx as usize >= len {
        return Ok(PresetQueueOutcome {
            applied: false,
            changed: false,
            queue_len: len,
        });
    }
    let old = groups.clone();
    groups[idx as usize] = ids_to_json(list);
    let changed = write_preset_queue(state, &room_type, room_slot_id, &old, &groups)?;
    Ok(PresetQueueOutcome {
        applied: true,
        changed,
        queue_len: groups.len(),
    })
}

/// 槽位的房间类型（roomSlots[slot].roomId）；空串/缺失返回 None。
fn preset_room_type(state: &mut PlayerState, room_slot_id: &str) -> Option<String> {
    let room_id = state
        .get(&["building", "roomSlots", room_slot_id, "roomId"])?
        .as_str()
        .map(str::to_string)?;
    if room_id.is_empty() {
        return None;
    }
    Some(room_id)
}

/// 房间对象里的预设队列（不存在时按空队列处理）；房间对象本身缺失时返回 None（= no-op）。
fn read_preset_queue(
    state: &mut PlayerState,
    room_type: &str,
    room_slot_id: &str,
) -> Option<Vec<serde_json::Value>> {
    let room = state.get(&["building", "rooms", room_type, room_slot_id])?;
    if !room.is_object() {
        return None;
    }
    Some(
        room.get("presetQueue")
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default(),
    )
}

/// 写回预设队列；同值不标脏。
fn write_preset_queue(
    state: &mut PlayerState,
    room_type: &str,
    room_slot_id: &str,
    old: &[serde_json::Value],
    new: &[serde_json::Value],
) -> Result<bool, RuleError> {
    if old == new {
        return Ok(false);
    }
    state.set_value(
        &["building", "rooms", room_type, room_slot_id, "presetQueue"],
        serde_json::Value::Array(new.to_vec()),
    )?;
    Ok(true)
}

/// 当前排班（roomSlots[slot].charInstIds），缺失按空列表。
fn current_assignment(state: &mut PlayerState, room_slot_id: &str) -> Vec<i64> {
    state
        .get(&["building", "roomSlots", room_slot_id, "charInstIds"])
        .and_then(|value| value.as_array().cloned())
        .map(|values| values.iter().filter_map(serde_json::Value::as_i64).collect())
        .unwrap_or_default()
}

/// 干员组 → JSON 数组（整数直写）。
fn ids_to_json(ids: &[i64]) -> serde_json::Value {
    serde_json::Value::Array(ids.iter().map(|id| serde_json::Value::from(*id)).collect())
}

// ==================== 预设队列增删改单测 ====================

#[cfg(test)]
mod preset_crud_tests {
    use super::*;

    const SAVE: &str = r#"{
        "status": {"gold": 100},
        "inventory": {"3131": 5},
        "building": {
            "status": {"labor": {"value": 225, "maxValue": 225, "lastUpdateTime": 1737728926}},
            "chars": {
                "11": {"ap": 0},
                "22": {"ap": 8640000},
                "33": {"ap": 100},
                "44": {"ap": 100}
            },
            "roomSlots": {
                "slot_15": {"roomId": "MANUFACTURE", "level": 3, "state": 2, "charInstIds": [11, -1, -1]},
                "slot_26": {"roomId": "POWER", "level": 3, "state": 2, "charInstIds": [33]},
                "slot_2": {"roomId": "", "level": 0, "state": 0, "charInstIds": []}
            },
            "rooms": {
                "MANUFACTURE": {"slot_15": {"state": 1, "presetQueue": [[11, 22, -1]]}},
                "POWER": {"slot_26": {}}
            },
            "furniture": {}
        }
    }"#;

    fn load() -> PlayerState {
        PlayerState::from_save_str(SAVE).expect("synthetic save")
    }

    fn queue_of(state: &mut PlayerState, room_type: &str, slot: &str) -> Vec<Vec<i64>> {
        state
            .get(&["building", "rooms", room_type, slot, "presetQueue"])
            .and_then(|value| value.as_array().cloned())
            .map(|groups| {
                groups
                    .iter()
                    .map(|group| {
                        group
                            .as_array()
                            .map(|ids| ids.iter().filter_map(serde_json::Value::as_i64).collect())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn add_appends_current_assignment() {
        let mut state = load();
        let outcome = add_preset_queue(&mut state, "slot_15", None).unwrap();
        assert!(outcome.applied);
        assert!(outcome.changed);
        assert_eq!(outcome.queue_len, 2);
        assert_eq!(
            queue_of(&mut state, "MANUFACTURE", "slot_15"),
            vec![vec![11, 22, -1], vec![11, -1, -1]]
        );
        let delta = state.take_delta_json().expect("delta");
        assert!(delta.contains("presetQueue"));
        assert!(delta.contains("slot_15"));
    }

    #[test]
    fn add_with_explicit_list_creates_missing_queue() {
        let mut state = load();
        let outcome = add_preset_queue(&mut state, "slot_26", Some(&[33, 44])).unwrap();
        assert!(outcome.applied && outcome.changed);
        assert_eq!(
            queue_of(&mut state, "POWER", "slot_26"),
            vec![vec![33, 44]]
        );
    }

    #[test]
    fn add_noops_for_roomless_or_unknown_slot() {
        let mut state = load();
        for slot in ["slot_2", "slot_99", ""] {
            let outcome = add_preset_queue(&mut state, slot, None).unwrap();
            assert!(!outcome.applied, "{slot} should be a no-op");
            assert!(!outcome.changed);
        }
        assert!(state.take_delta_json().is_none(), "no-op must not dirty state");
    }

    #[test]
    fn delete_removes_by_index_and_defaults_to_zero() {
        let mut state = load();
        // 先追加一组，让队列变成两组
        add_preset_queue(&mut state, "slot_15", Some(&[7, 8])).unwrap();
        let _ = state.take_delta_json();
        let outcome = delete_preset_queue(&mut state, "slot_15", Some(1)).unwrap();
        assert!(outcome.applied && outcome.changed);
        assert_eq!(outcome.queue_len, 1);
        assert_eq!(queue_of(&mut state, "MANUFACTURE", "slot_15"), vec![vec![11, 22, -1]]);
        let outcome = delete_preset_queue(&mut state, "slot_15", None).unwrap();
        assert!(outcome.applied && outcome.changed);
        assert_eq!(outcome.queue_len, 0);
        assert!(queue_of(&mut state, "MANUFACTURE", "slot_15").is_empty());
    }

    #[test]
    fn delete_out_of_range_is_unchanged() {
        let mut state = load();
        let _ = state.take_delta_json();
        for index in [Some(9_i64), Some(-1)] {
            let outcome = delete_preset_queue(&mut state, "slot_15", index).unwrap();
            assert!(!outcome.applied);
            assert!(!outcome.changed);
            assert_eq!(outcome.queue_len, 1);
        }
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn edit_replaces_group_and_requires_queue() {
        let mut state = load();
        let skipped = edit_preset_queue(&mut state, "slot_15", Some(0), None).unwrap();
        assert!(!skipped.applied && !skipped.changed);
        let outcome = edit_preset_queue(&mut state, "slot_15", Some(0), Some(&[7, 8, -1])).unwrap();
        assert!(outcome.applied && outcome.changed);
        assert_eq!(
            queue_of(&mut state, "MANUFACTURE", "slot_15"),
            vec![vec![7, 8, -1]]
        );
        let out_of_range =
            edit_preset_queue(&mut state, "slot_15", Some(5), Some(&[1, 2, -1])).unwrap();
        assert!(!out_of_range.applied && !out_of_range.changed);
        let no_slot = edit_preset_queue(&mut state, "slot_99", Some(0), Some(&[1, 2, -1])).unwrap();
        assert!(!no_slot.applied);
    }

    #[test]
    fn repeated_edit_is_unchanged() {
        let mut state = load();
        edit_preset_queue(&mut state, "slot_15", Some(0), Some(&[7, 8, -1])).unwrap();
        assert!(state.take_delta_json().is_some());
        let again = edit_preset_queue(&mut state, "slot_15", Some(0), Some(&[7, 8, -1])).unwrap();
        assert!(again.applied);
        assert!(!again.changed);
        assert!(state.take_delta_json().is_none());
    }
}
