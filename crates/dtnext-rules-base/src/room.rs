//! 换班前按旧速度推进制造、贸易和训练，写入排班后先处理「患难之交」，再重算心情与速度。
//! 派驻以 roomSlots 的 charInstIds 为准，训练室另需同步 trainer 和 trainee。

use std::collections::HashSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::mood::read_building_ap;
use crate::RuleError;

/// 房间容量所在表与容器字段（manifest 里的字段名）。
pub use dtnext_rules_core::tables::BUILDING_TABLE;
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
    InvalidRoom,
    InvalidInstance { inst_id: i64 },
    DuplicateInstance { inst_id: i64 },
    /// 进驻人数超过房间等级上限。
    OverCapacity { assigned: i64, capacity: i64 },
    /// 干员已有在训或待领取的计划，不能移出该训练位。
    TrainingLocked { inst_id: i64 },
    /// 新入训练位的干员不在本级专精候选中。
    TraineeNotEligible { inst_id: i64 },
}

fn validate_assignment(
    state: &mut PlayerState, package: Option<&Package>, slot: &Value, ids: &[i64],
) -> Option<AssignReject> {
    let room_type = slot["roomId"].as_str().unwrap_or_default();
    let level = slot["level"].as_i64().unwrap_or(0);
    let assigned = ids.iter().filter(|id| **id > 0).count() as i64;
    let mut seen = HashSet::new();
    for &inst_id in ids {
        if inst_id == -1 {
            continue;
        }
        let key = inst_id.to_string();
        if inst_id <= 0 || !state.contains(&["troop", "chars", &key])
            || !state.contains(&["building", "chars", &key])
        {
            return Some(AssignReject::InvalidInstance { inst_id });
        }
        if !seen.insert(inst_id) {
            return Some(AssignReject::DuplicateInstance { inst_id });
        }
    }
    if assigned == 0 {
        return None;
    }
    if slot["state"].as_i64() != Some(2) || level < 1 || matches!(room_type, "" | "NONE") {
        return Some(AssignReject::InvalidRoom);
    }
    if let Some(package) = package {
        let Some(capacity) = room_capacity(package, room_type, level) else {
            // FlatBuffers omit a zero MaxStationedNum; special passages have no seats.
            return Some(AssignReject::InvalidRoom);
        };
        if assigned > capacity || ids.iter().skip(capacity.max(0) as usize).any(|id| *id > 0) {
            return Some(AssignReject::OverCapacity { assigned, capacity });
        }
        if room_type == TRAINING_ROOM {
            // 席位 0 是助教，席位 1 才是学员。只验证新进学员，不能因旧档
            // 已在席或刚升满而阻止调整助教或撤出学员。
            let old_trainee = slot["charInstIds"].get(1).and_then(Value::as_i64);
            if let Some(inst_id) = ids.get(1).copied().filter(|id| *id > 0 && Some(*id) != old_trainee)
            {
                if !crate::specialization::can_select_trainee(state, package, inst_id, level) {
                    return Some(AssignReject::TraineeNotEligible { inst_id });
                }
            }
        }
    }
    None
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
/// `now` 用于先把旧速度的生产区间结算到请求时刻，禁止换班后追溯套用新速度。
/// package 为 None（没有内容包）时跳过上限校验且只能结算训练，其余语义不变。
pub fn assign_char(state: &mut PlayerState, package: Option<&Package>, now: i64, room_slot_id: &str, char_inst_ids: &[i64]) -> Result<AssignOutcome, RuleError> {
    assign_char_inner(state, package, now, room_slot_id, char_inst_ids, true)
}

#[doc(hidden)]
pub fn replay_pre_station_validation_assign_char(state: &mut PlayerState, package: Option<&Package>, now: i64, room_slot_id: &str, char_inst_ids: &[i64]) -> Result<AssignOutcome, RuleError> {
    assign_char_inner(state, package, now, room_slot_id, char_inst_ids, false)
}

fn assign_char_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
    char_inst_ids: &[i64],
    strict: bool,
) -> Result<AssignOutcome, RuleError> {
    // 快照当前房间槽位（48 项，值很小）；后续写操作走单路径 delta。
    let slots = state
        .get(&["building", "roomSlots"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let Some(target) = slots.get(room_slot_id).filter(|value| value.is_object()) else {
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

    if strict {
        if let Some(reject) = validate_assignment(state, package, target, char_inst_ids) {
            return Ok(AssignOutcome { changed: false, reject: Some(reject) });
        }
    }
    // 历史 WAL 使用原容量语义。现行规则已在上方校验。（官方按房间等级配置；无内容包时跳过）。
    let assigned = char_inst_ids.iter().filter(|id| **id > 0).count() as i64;
    if let Some(package) = package.filter(|_| !strict) {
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

    let tracked = crate::specialization::training_assist_enabled(state);
    let conflict = if tracked {
        tracked_training_conflict(state, room_slot_id, char_inst_ids)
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

    let wanted: HashSet<i64> = char_inst_ids.iter().copied().filter(|id| *id > 0).collect();
    let target_same = slots
        .get(room_slot_id)
        .and_then(|slot| slot.get("charInstIds"))
        .and_then(Value::as_array)
        .is_some_and(|ids| {
            ids.iter()
                .map(Value::as_i64)
                .eq(char_inst_ids.iter().copied().map(Some))
        });
    let moved_from_other = slots.iter().any(|(slot_key, slot_value)| {
        slot_key != room_slot_id
            && slot_value
                .get("charInstIds")
                .and_then(Value::as_array)
                .is_some_and(|ids| {
                    ids.iter()
                        .filter_map(Value::as_i64)
                        .any(|id| wanted.contains(&id))
                })
    });
    if target_same && !moved_from_other && (tracked || room_id != TRAINING_ROOM) {
        return Ok(AssignOutcome::default());
    }

    // 换班会改写房间 speed；先用旧速度推进到请求时刻，禁止把新速度追溯应用到历史区间。
    crate::accrue::accrue_building_outputs_to(state, package, now)?;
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
    if !tracked && room_id == TRAINING_ROOM && char_inst_ids.len() >= 2 {
        changed |= sync_training_room(state, room_slot_id, char_inst_ids[0], char_inst_ids[1])?;
    }

    // 宿舍「患难之交」：满心情进驻者与前一位互换心情（官方在换班后、重算档位前做）。
    if room_id == DORMITORY_ROOM {
        let previous = slot_members(slots.get(room_slot_id));
        count_dorm_entries(state, package, now, &previous, char_inst_ids)?;
        if dorm_entry_order_enabled(state) {
            changed |= apply_dorm_entries(
                state, package, room_slot_id, &previous, char_inst_ids,
            )?;
        } else {
            changed |= crate::mood::apply_dorm_mood_exchange(state, package, room_slot_id)? > 0;
        }
    }

    // 换班后立即重算心情档位（官方客户端不等下一次 sync）。
    crate::accrue::refresh_staffing(state, package, now)?;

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

fn locked_trainees(state: &mut PlayerState) -> Vec<(String, i64)> {
    state
        .get(&["building", "rooms", TRAINING_ROOMS_FIELD])
        .and_then(|rooms| rooms.as_object().cloned())
        .into_iter()
        .flatten()
        .filter_map(|(slot, room)| {
            let trainee = &room["trainee"];
            let inst = trainee["charInstId"].as_i64().filter(|id| *id > 0)?;
            matches!(trainee["state"].as_i64(), Some(1 | 2)).then_some((slot, inst))
        })
        .collect()
}

fn tracked_training_conflict(state: &mut PlayerState, slot: &str, ids: &[i64]) -> Option<i64> {
    locked_trainees(state).into_iter().find_map(|(training_slot, inst)| {
        let conflict = if training_slot == slot {
            ids.get(1).copied() != Some(inst) || ids.first().copied() == Some(inst)
        } else {
            ids.contains(&inst)
        };
        conflict.then_some(inst)
    })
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
    changed |= state.set_value(&as_path(&trainer_path), Value::from(trainer))?;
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

// 指定名单时直接排班，仅给槽位时自动选组，空请求按槽位键顺序处理全基建。
// 自动选组比较 clamp(ap / FULL_AP, 0, 1) 的平均值，排除训练位和涣散干员，平手取前组。

/// 心情满值（与 accrue::MAX_CHAR_AP 同值，单位 AP）。
pub const FULL_AP: i64 = 8_640_000;
const TIMED_AUTO_PRESET: &[&str] = &["building", "timedAutoPresetSince"];
const DORM_ENTRY_ORDER: &[&str] = &["building", "dormEntryOrderSince"];

pub fn dorm_entry_order_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, DORM_ENTRY_ORDER).is_some()
}

pub fn enable_dorm_entry_order(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, DORM_ENTRY_ORDER, now)?;
    Ok(())
}

fn slot_members(slot: Option<&Value>) -> Vec<i64> {
    slot.and_then(|slot| slot["charInstIds"].as_array())
        .into_iter()
        .flatten()
        .map(|id| id.as_i64().unwrap_or(-1))
        .collect()
}

fn count_dorm_entries(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    before: &[i64],
    after: &[i64],
) -> Result<(), RuleError> {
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
) -> Result<bool, RuleError> {
    let Some(package) = package else {
        return Ok(false);
    };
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

pub fn timed_auto_preset_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, TIMED_AUTO_PRESET).is_some()
}

pub fn enable_timed_auto_preset(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, TIMED_AUTO_PRESET, now)?;
    Ok(())
}

fn with_current_preset_mood<T>(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    apply: impl FnOnce(&mut PlayerState) -> Result<(T, bool), RuleError>,
) -> Result<T, RuleError> {
    if package.is_none()
        || !timed_auto_preset_enabled(state)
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
pub fn batch_change_work_char(state: &mut PlayerState, package: Option<&Package>, now: i64, room_slot_id: Option<&str>, char_inst_ids: Option<&[i64]>) -> Result<BatchOutcome, RuleError> {
    batch_change_work_char_inner(state, package, now, room_slot_id, char_inst_ids, true)
}

#[doc(hidden)]
pub fn replay_pre_station_validation_batch_change_work_char(state: &mut PlayerState, package: Option<&Package>, now: i64, room_slot_id: Option<&str>, char_inst_ids: Option<&[i64]>) -> Result<BatchOutcome, RuleError> {
    batch_change_work_char_inner(state, package, now, room_slot_id, char_inst_ids, false)
}

fn batch_change_work_char_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: Option<&str>,
    char_inst_ids: Option<&[i64]>,
    strict: bool,
) -> Result<BatchOutcome, RuleError> {
    let apply = |state: &mut PlayerState| {
        apply_batch_change_work_char(state, package, now, room_slot_id, char_inst_ids, strict)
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
    strict: bool,
) -> Result<(BatchOutcome, bool), RuleError> {
    let slots = room_slots(state);
    let mut targets: Vec<(String, Vec<i64>)> = Vec::new();
    match (room_slot_id, char_inst_ids) {
        (None, _) => {
            // 空体全局自动：所有房间，按槽位名排序保证确定性。
            let mut keys: Vec<String> = slots.keys().cloned().collect();
            keys.sort();
            let training = preset_exclusions(state, strict);
            for sid in keys {
                // 全局轮换只处理空岗和有涣散干员的工作区，不把健康班组换下来。
                if strict {
                    let ids = slot_members(slots.get(&sid));
                    let mut stationed = ids.iter().copied().filter(|id| *id > 0).peekable();
                    if stationed.peek().is_some()
                        && !stationed.any(|id| read_building_ap(state, &id.to_string()).is_some_and(|ap| ap <= 0.0))
                    {
                        continue;
                    }
                }
                if let Some(group) = pick_highest_ap_preset(state, &sid, &training, package, strict) {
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
            let training = preset_exclusions(state, strict);
            match pick_highest_ap_preset(state, sid, &training, package, strict) {
                Some(group) => targets.push((sid.to_string(), group)),
                None => {
                    tracing::debug!(slot = sid, "batchChangeWorkChar: room has no preset queue")
                }
            }
        }
    }

    if strict {
        targets.retain(|(sid, group)| {
            slots.get(sid).is_some_and(|slot| {
                validate_assignment(state, package, slot, group).is_none()
                    && tracked_training_conflict(state, sid, group).is_none()
            })
        });
        if targets.is_empty() {
            return Ok((BatchOutcome { auto: room_slot_id.is_none(), ..BatchOutcome::default() }, false));
        }
    }
    if !targets.is_empty() {
        // 先按旧速度结算，再批量改排班。
        crate::accrue::accrue_building_outputs_to(state, package, now)?;
    }
    let mut outcome = BatchOutcome {
        auto: room_slot_id.is_none(),
        ..BatchOutcome::default()
    };
    let tracked = crate::specialization::training_assist_enabled(state);
    let mut applied_slots = Vec::with_capacity(targets.len());
    for (sid, target) in targets {
        if tracked && tracked_training_conflict(state, &sid, &target).is_some() {
            continue;
        }
        // 先把这些干员从其它房间清成 -1（目标房间随后整体覆盖）。
        let wanted: HashSet<i64> = target.iter().copied().filter(|id| *id > 0).collect();
        let current_slots = room_slots(state);
        for other in current_slots.keys() {
            if other == &sid {
                continue;
            }
            clear_ids_from_slot(state, other, &wanted)?;
        }
        let list: Vec<serde_json::Value> = target
            .iter()
            .map(|id| serde_json::Value::from(*id))
            .collect();
        state.set_value(
            &["building", "roomSlots", sid.as_str(), "charInstIds"],
            serde_json::Value::Array(list),
        )?;
        if slots[&sid]["roomId"].as_str() == Some(DORMITORY_ROOM) {
            let old: Vec<_> = current_slots.get(&sid)
                .and_then(|slot| slot["charInstIds"].as_array())
                .into_iter().flatten()
                .map(|value| value.as_i64().unwrap_or(-1))
                .collect();
            count_dorm_entries(state, package, now, &old, &target)?;
            if dorm_entry_order_enabled(state) {
                apply_dorm_entries(state, package, &sid, &old, &target)?;
            }
        }
        applied_slots.push(sid);
    }
    let applied = !applied_slots.is_empty();
    // 不同房间的预设可包含同一干员，后处理的房间会清空先前的席位。
    for sid in applied_slots {
        let before = slots[&sid]["charInstIds"].as_array().map(Vec::as_slice).unwrap_or_default();
        let changed = positional_changes(before, &current_assignment(state, &sid));
        if changed > 0 {
            outcome.changed_count += changed;
            outcome.changed_slots.push(sid);
        }
    }
    crate::accrue::refresh_staffing(state, package, now)?;
    Ok((outcome, applied))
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

fn preset_limit(package: &Package, room: &str) -> Option<usize> {
    let root = package.root_record(BUILDING_TABLE, "clz_Torappu_BuildingData")?;
    let config = root.records("SlotPrequeDatas").find(|row| row.str("Key") == Some(room))?
        .table("Value")?;
    if config.bool("IsPreque") != Some(true) {
        return None;
    }
    usize::try_from(config.i64("PrequeNum")?).ok().filter(|n| *n > 0)
}

fn locked_dorm_members(state: &mut PlayerState) -> HashSet<i64> {
    let mut members = HashSet::new();
    for (key, slot) in room_slots(state) {
        if slot["roomId"].as_str() == Some(DORMITORY_ROOM) {
            for (id, locked) in slot_members(Some(&slot)).into_iter().zip(locked_rest_seats(state, &key)) {
                if locked && id > 0 {
                    members.insert(id);
                }
            }
        }
    }
    members
}

// 快速切换不能调走训练位（含空闲学员）和宿舍锁定区；旧记录仍排除助教。
fn preset_exclusions(state: &mut PlayerState, strict: bool) -> HashSet<i64> {
    if strict {
        let mut blocked = locked_dorm_members(state);
        for slot in room_slots(state).values() {
            if slot["roomId"].as_str() == Some(TRAINING_ROOM) {
                if let Some(id) = slot["charInstIds"][1].as_i64().filter(|id| *id > 0) {
                    blocked.insert(id);
                }
            }
        }
        blocked.extend(locked_trainees(state).into_iter().map(|(_, id)| id));
        return blocked;
    }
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

/// PRTS《罗德岛基建》r440697：工作成员相同即视为已应用，座次和空位不参与比较。
fn already_working(state: &mut PlayerState, slot: &str, members: &[i64]) -> bool {
    current_assignment(state, slot).into_iter().filter(|id| *id > 0).collect::<HashSet<_>>()
        == members.iter().copied().filter(|id| *id > 0).collect()
}

/// 房间预设队列里"心情比例最高"的一组；没有队列 / 全被排除时返回 None。
fn pick_highest_ap_preset(
    state: &mut PlayerState,
    room_slot_id: &str,
    training: &HashSet<i64>,
    package: Option<&Package>,
    strict: bool,
) -> Option<Vec<i64>> {
    let room_id = state
        .get(&["building", "roomSlots", room_slot_id, "roomId"])
        .and_then(|value| value.as_str().map(str::to_string))?;
    let queue = state
        .get(&[
            "building",
            "rooms",
            room_id.as_str(),
            room_slot_id,
            "presetQueue",
        ])
        .and_then(|value| value.as_array().cloned())?;
    let mut best: Option<Vec<i64>> = None;
    let mut best_ratio = -1.0_f64;
    let limit = match package.filter(|_| strict) {
        Some(package) => preset_limit(package, &room_id)?,
        None => queue.len(),
    };
    for group in queue.iter().take(limit) {
        let Some(values) = group.as_array() else {
            continue;
        };
        if strict {
            let Some(ids) = values.iter().map(Value::as_i64).collect::<Option<Vec<_>>>() else {
                continue;
            };
            let slot = state.get(&["building", "roomSlots", room_slot_id])?;
            if validate_assignment(state, package, &slot, &ids).is_some() {
                continue;
            }
        }
        let members: Vec<i64> = values
            .iter()
            .filter_map(serde_json::Value::as_i64)
            .filter(|id| *id > 0)
            .collect();
        if members.is_empty() || (strict && already_working(state, room_slot_id, &members)) {
            continue;
        }
        if members.iter().any(|id| training.contains(id)) {
            continue;
        }
        let mut sum = 0.0_f64;
        let mut dispersed = false;
        for inst_id in &members {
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

// 原生请求无业务字段；显式干员列表为兼容入口。现行规则参照 PRTS《罗德岛基建》
// 批量编辑以及「相见欢」锁位公告：可用床位优先选低心情干员，满心情者仅在
// 指定床位被替换时离开。床位按氛围优先、楼层靠上、位置靠前排列。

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

fn locked_rest_seats(state: &mut PlayerState, slot: &str) -> Vec<bool> {
    match state.get(&["building", "rooms", DORMITORY_ROOM, slot, "lockQueue"]) {
        Some(Value::Array(seats)) => seats.into_iter()
            .map(|seat| seat.as_bool().unwrap_or(seat.as_i64().unwrap_or(0) != 0))
            .collect(),
        _ => Vec::new(),
    }
}

/// 原生空请求自动安排未进驻、心情未满的干员，按心情从低到高排入可用宿舍位。
pub fn batch_rest_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_ids: Option<&[i64]>,
) -> Result<RestOutcome, RuleError> {
    crate::accrue::accrue_building_outputs_to(state, package, now)?;
    let mut outcome = RestOutcome::default();
    let modern = super::historical::dorm_lock_active(package, now);
    let locked: HashSet<i64> = if crate::specialization::training_assist_enabled(state) {
        locked_trainees(state).into_iter().map(|(_, inst)| inst).collect()
    } else {
        HashSet::new()
    };

    // 1) 显式列表：把这些人从所有房间清成 -1。
    if let Some(list) = char_inst_ids {
        let wanted: HashSet<i64> = list
            .iter()
            .copied()
            .filter(|id| *id > 0 && !locked.contains(id))
            .collect();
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
                let seat_locks = if modern {
                    locked_rest_seats(state, &sid)
                } else {
                    Vec::new()
                };
                let mut changed = false;
                let mut next: Vec<Value> = Vec::with_capacity(array.len());
                for (index, entry) in array.iter().enumerate() {
                    let id = entry.as_i64().unwrap_or(-1);
                    if id > 0 && wanted.contains(&id) && !seat_locks.get(index).copied().unwrap_or(false) {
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

    // 自动休整：未进驻且心情未满，旧版本只选心情耗尽者。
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
        let mut dorms: Vec<(String, Vec<i64>)> = slots
            .iter()
            .filter(|(_, slot)| slot.get("roomId").and_then(Value::as_str) == Some("DORMITORY"))
            .map(|(sid, slot)| {
                let ids = slot
                    .get("charInstIds")
                    .and_then(Value::as_array)
                    .map(|array| {
                        array
                            .iter()
                            .map(|entry| entry.as_i64().unwrap_or(-1))
                            .collect()
                    })
                    .unwrap_or_default();
                (sid.clone(), ids)
            })
            .collect();
        if modern {
            let floor_ranks = package.map(crate::intimacy::layout_dorm_storey_rank).unwrap_or_default();
            dorms.sort_by_cached_key(|(sid, _)| {
                let comfort = state.get_i64(&["building", "rooms", DORMITORY_ROOM, sid, "comfort"]).unwrap_or(0);
                let floor = floor_ranks.get(sid).copied().unwrap_or(i64::MAX);
                (std::cmp::Reverse(comfort), floor, sid.clone())
            });
        } else {
            dorms.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
        }

        let mut cursor = 0usize;
        for (sid, ids) in dorms {
            if cursor >= candidates.len() {
                break;
            }
            let locked = preset_queue_locked(state, &sid);
            let seat_locks = if modern { locked_rest_seats(state, &sid) } else { Vec::new() };
            // 新建宿舍与撤空后的 charInstIds 可以是 []，不代表没有空床。
            let mut next = ids.clone();
            let capacity = if let Some(package) = package {
                let slot = &slots[&sid];
                let level = crate::construction::completed_slot_level(
                    slot["state"].as_i64().unwrap_or_default(),
                    slot["level"].as_i64().unwrap_or_default(),
                );
                let Some(capacity) = room_capacity(package, DORMITORY_ROOM, level) else {
                    continue;
                };
                capacity.max(0) as usize
            } else {
                ids.len()
            };
            next.resize(next.len().max(capacity), -1);
            let mut changed = false;
            for index in 0..capacity {
                if cursor >= candidates.len() {
                    break;
                }
                if seat_locks.get(index).copied().unwrap_or(false) {
                    continue;
                }
                if next[index] <= 0 {
                    next[index] = candidates[cursor].0;
                    cursor += 1;
                    outcome.filled += 1;
                    changed = true;
                    continue;
                }
                if locked {
                    continue;
                }
                if read_building_ap(state, &next[index].to_string()).unwrap_or(0.0) >= FULL_AP as f64 {
                    next[index] = candidates[cursor].0;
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
                count_dorm_entries(state, package, now, &ids, &next)?;
                if dorm_entry_order_enabled(state) {
                    apply_dorm_entries(state, package, &sid, &ids, &next)?;
                }
            }
        }
    }

    outcome.changed = outcome.removed > 0 || outcome.filled > 0;
    crate::accrue::refresh_staffing(state, package, now)?;
    Ok(outcome)
}

/// 宿舍是否被锁定（`dnExt.building.presetQueues[slotId].locked`，私服扩展字段）。
fn preset_queue_locked(state: &mut PlayerState, room_slot_id: &str) -> bool {
    crate::ext::ext_get(state, &["building", "presetQueues", room_slot_id, "locked"])
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

/// 一次「使用预设队列」的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsePresetOutcome {
    /// 是否真的应用了一组预设（no-op 时为 false）。
    pub applied: bool,
    /// 被应用的干员组（逐位，含 -1 空位；no-op 时为空）。
    pub char_inst_ids: Vec<i64>,
}

/// 按客户端 index 应用指定预设；省略 index 保留旧自动换班模式。
///
/// 无效索引、损坏队列、未知/重复干员或训练位冲突均在结算前拒绝，不产生状态变化。
/// 容量与派驻副作用复用 assign_char；显式选择不按心情高低替换成其它队列。
pub fn use_one_preset_queue_at(state: &mut PlayerState, package: Option<&Package>, now: i64, room_slot_id: &str, index: Option<i64>) -> Result<UsePresetOutcome, RuleError> {
    use_one_preset_queue_at_inner(state, package, now, room_slot_id, index, true)
}

#[doc(hidden)]
pub fn replay_pre_station_validation_use_one_preset_queue_at(state: &mut PlayerState, package: Option<&Package>, now: i64, room_slot_id: &str, index: Option<i64>) -> Result<UsePresetOutcome, RuleError> {
    use_one_preset_queue_at_inner(state, package, now, room_slot_id, index, false)
}

fn use_one_preset_queue_at_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
    index: Option<i64>,
    strict: bool,
) -> Result<UsePresetOutcome, RuleError> {
    let Some(index) = index else {
        return use_one_preset_queue_inner(state, package, now, room_slot_id, strict);
    };
    let Ok(index) = usize::try_from(index) else {
        return Ok(UsePresetOutcome::default());
    };
    let Some(room_type) = preset_room_type(state, room_slot_id) else {
        return Ok(UsePresetOutcome::default());
    };
    let Some(queue) = read_preset_queue(state, &room_type, room_slot_id) else {
        return Ok(UsePresetOutcome::default());
    };
    let Some(values) = queue.get(index).and_then(Value::as_array) else {
        return Ok(UsePresetOutcome::default());
    };
    // 不用 filter_map，避免损坏条目被静默删掉后把后续干员向前移位。
    let Some(group) = values.iter().map(Value::as_i64).collect::<Option<Vec<_>>>() else {
        return Ok(UsePresetOutcome::default());
    };
    if strict && package.is_some_and(|pkg| preset_limit(pkg, &room_type).is_none_or(|n| index >= n)) {
        return Ok(UsePresetOutcome::default());
    }
    let training = if strict { locked_dorm_members(state) } else { preset_exclusions(state, false) };
    let mut members = HashSet::new();
    for inst_id in group.iter().copied().filter(|id| *id > 0) {
        let inst_key = inst_id.to_string();
        if !members.insert(inst_id)
            || training.contains(&inst_id)
            || !state
                .get(&["building", "chars", inst_key.as_str()])
                .is_some_and(|value| value.is_object())
        {
            return Ok(UsePresetOutcome::default());
        }
    }
    if strict && (members.is_empty() || already_working(state, room_slot_id, &group)) {
        return Ok(UsePresetOutcome::default());
    }
    let outcome = assign_char_inner(state, package, now, room_slot_id, &group, strict)?;
    if outcome.reject.is_some() {
        return Ok(UsePresetOutcome::default());
    }
    Ok(UsePresetOutcome {
        applied: true,
        char_inst_ids: group,
    })
}

/// 自动换班入口：应用房间预设队列里心情比例最高的一组。
pub fn use_one_preset_queue(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
) -> Result<UsePresetOutcome, RuleError> {
    use_one_preset_queue_inner(state, package, now, room_slot_id, true)
}

fn use_one_preset_queue_inner(
    state: &mut PlayerState, package: Option<&Package>, now: i64, room_slot_id: &str, strict: bool,
) -> Result<UsePresetOutcome, RuleError> {
    with_current_preset_mood(state, package, now, |state| {
        let outcome = apply_auto_preset_queue(state, package, now, room_slot_id, strict)?;
        let applied = outcome.applied;
        Ok((outcome, applied))
    })
}

fn apply_auto_preset_queue(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
    strict: bool,
) -> Result<UsePresetOutcome, RuleError> {
    let training = preset_exclusions(state, strict);
    let Some(group) = pick_highest_ap_preset(state, room_slot_id, &training, package, strict) else {
        tracing::info!(
            slot = room_slot_id,
            "useOnePresetQueue: no applicable preset group; no-op"
        );
        return Ok(UsePresetOutcome::default());
    };
    if crate::specialization::training_assist_enabled(state)
        && tracked_training_conflict(state, room_slot_id, &group).is_some()
    {
        return Ok(UsePresetOutcome::default());
    }
    let wanted: HashSet<i64> = group.iter().copied().filter(|id| *id > 0).collect();
    // 先按旧速度结算，再应用预设队列。
    crate::accrue::accrue_building_outputs_to(state, package, now)?;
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
    let original = slots.get(room_slot_id);
    if original.and_then(|slot| slot["roomId"].as_str()) == Some(DORMITORY_ROOM) {
        let previous = slot_members(original);
        count_dorm_entries(state, package, now, &previous, &group)?;
        if dorm_entry_order_enabled(state) {
            apply_dorm_entries(state, package, room_slot_id, &previous, &group)?;
        }
    }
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

// 官服 presetQueue 只存干员组数组，不含名称或锁定标记。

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
    package: Option<&Package>,
    room_slot_id: &str,
    char_inst_ids: Option<&[i64]>,
) -> Result<PresetQueueOutcome, RuleError> {
    let Some(room_type) = preset_room_type(state, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    let Some(mut groups) = read_preset_queue(state, &room_type, room_slot_id) else {
        return Ok(PresetQueueOutcome::default());
    };
    if package.is_none_or(|pkg| preset_limit(pkg, &room_type).is_none_or(|limit| groups.len() >= limit)) {
        return Ok(PresetQueueOutcome { queue_len: groups.len(), ..Default::default() });
    }
    let ids: Vec<i64> = match char_inst_ids {
        Some(list) => list.to_vec(),
        None => {
            let assigned = current_assignment(state, room_slot_id);
            // 原生新增空槽时，只复制尚未加入过本房预设的当前班组。
            let has_member = assigned.iter().any(|id| *id > 0);
            let overlaps = groups
                .iter()
                .filter_map(serde_json::Value::as_array)
                .flatten()
                .filter_map(serde_json::Value::as_i64)
                .any(|id| id > 0 && assigned.contains(&id));
            if has_member && !overlaps {
                assigned
            } else {
                Vec::new()
            }
        }
    };
    if !valid_preset_members(state, package, room_slot_id, &ids) {
        return Ok(PresetQueueOutcome { queue_len: groups.len(), ..Default::default() });
    }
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

fn valid_preset_members(
    state: &mut PlayerState, package: Option<&Package>, slot_id: &str, ids: &[i64],
) -> bool {
    let Some(slot) = state.get(&["building", "roomSlots", slot_id]) else { return false };
    let locked = locked_dorm_members(state);
    slot["state"].as_i64() == Some(2)
        && !ids.iter().any(|id| locked.contains(id))
        && validate_assignment(state, package, &slot, ids).is_none()
}

/// 覆盖指定下标的预设队列（/building/editPresetQueue）。
pub fn edit_preset_queue(
    state: &mut PlayerState,
    package: Option<&Package>,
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
    if package.is_none_or(|pkg| preset_limit(pkg, &room_type).is_none_or(|n| idx as usize >= n))
        || !valid_preset_members(state, package, room_slot_id, list)
    {
        return Ok(PresetQueueOutcome { queue_len: len, ..Default::default() });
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
        .map(|values| {
            values
                .iter()
                .filter_map(serde_json::Value::as_i64)
                .collect()
        })
        .unwrap_or_default()
}

/// 干员组 → JSON 数组（整数直写）。
fn ids_to_json(ids: &[i64]) -> serde_json::Value {
    serde_json::Value::Array(ids.iter().map(|id| serde_json::Value::from(*id)).collect())
}
