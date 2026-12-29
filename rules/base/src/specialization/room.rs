//! 客户端直接读取 trainee.charInstId，空位也必须保留 trainee 对象。
//! 训练室按标量字段写入，避免整条记录成为不可按子路径更新的 Raw 叶子。

use super::{
    assistance, training_skill, training_wisdom_enabled, wisdom, SpecReject, TRAINING_ASSIST,
    TRAINING_ROOMS_FIELD, TRAINING_ROOM_TYPE,
};
use dtnext_rules_core::character::{char_key, char_row, ProfileRow};
use dtnext_rules_core::prelude::*;

const SEAT_EMPTY: i64 = 0;
pub(super) const SEAT_TRAINING: i64 = 1;
pub(super) const SEAT_COMPLETE: i64 = 2;
const SEAT_WAITING: i64 = 3;

pub(crate) fn seat_path<'a>(slot: &'a str, seat: &'a str, field: &'a str) -> [&'a str; 6] {
    ["building", "rooms", TRAINING_ROOMS_FIELD, slot, seat, field]
}

pub(super) fn training_rooms(state: &mut PlayerState) -> Option<Map<String, Value>> {
    match state.get(&["building", "rooms", TRAINING_ROOMS_FIELD])? {
        Value::Object(rooms) => Some(rooms),
        _ => None,
    }
}

fn room_trainee(room: &Value) -> Option<&Map<String, Value>> {
    room.field_object("trainee")
}

pub(super) fn trainee_inst(room: &Value) -> i64 {
    room_trainee(room)
        .and_then(|trainee| trainee.get("charInstId"))
        .and_then(Value::as_i64)
        .unwrap_or(-1)
}

pub(super) fn trainee_skill(room: &Value) -> Option<i64> {
    room["trainee"]["targetSkill"].as_i64()
}

pub(super) fn trainee_state(room: &Value) -> i64 {
    room_trainee(room)
        .and_then(|trainee| trainee.get("state"))
        .and_then(Value::as_i64)
        .unwrap_or(SEAT_EMPTY)
}

#[derive(Clone, Copy)]
pub(super) struct TrainingRoom<'a> {
    pub slot: &'a str,
    pub data: &'a Value,
}

impl TrainingRoom<'_> {
    pub fn trainer(self, state: &mut PlayerState) -> i64 {
        trainer_inst(self.data, &room_chars(state, self.slot))
    }
}

pub(super) fn find_room<'a>(
    rooms: &'a Map<String, Value>,
    char_inst_id: Option<i64>,
    target_skill: Option<i64>,
    waiting_only: bool,
) -> Option<TrainingRoom<'a>> {
    rooms
        .iter()
        .filter(|(_, room)| {
            let inst = trainee_inst(room);
            if let Some(wanted) = char_inst_id {
                return inst > 0 && inst == wanted;
            }
            let stored = trainee_skill(room).unwrap_or(-1);
            inst > 0
                && (!waiting_only || trainee_state(room) == SEAT_WAITING)
                && target_skill.is_none_or(|wanted| stored == -1 || stored == wanted)
        })
        .min_by_key(|(slot, _)| *slot)
        .map(|(slot, data)| TrainingRoom { slot, data })
}

pub(super) fn first_training_room(rooms: &Map<String, Value>) -> Option<TrainingRoom<'_>> {
    rooms
        .iter()
        .min_by_key(|(slot, room)| {
            let occupied = trainee_inst(room) > 0 && trainee_state(room) != SEAT_EMPTY;
            (occupied, *slot)
        })
        .map(|(slot, data)| TrainingRoom { slot, data })
}

pub(super) fn resolve_target(
    selected: Option<TrainingRoom<'_>>,
    char_inst_id: Option<i64>,
    target_skill: Option<i64>,
) -> Result<(i64, i64), SpecReject> {
    let inst = char_inst_id
        .or_else(|| selected.map(|room| trainee_inst(room.data)))
        .filter(|&inst| inst > 0)
        .ok_or(SpecReject::NoTrainee)?;
    let skill = target_skill
        .filter(|&index| index >= 0)
        .or_else(|| {
            selected
                .and_then(|room| trainee_skill(room.data))
                .filter(|&index| index >= 0)
        })
        .ok_or(SpecReject::NoSkill)?;
    Ok((inst, skill))
}

pub(super) fn skill_level_limit(package: &Package, room_level: i64) -> Option<i64> {
    crate::construction::facility_phase(package, "TrainingData", room_level)?
        .i64("SpecSkillLvlLimit")
        .filter(|limit| *limit > 0)
}

pub(super) use crate::room::current_assignment as room_chars;

pub(super) fn trainer_inst(room: &Value, slot_chars: &[i64]) -> i64 {
    let from_room = room
        .get("trainer")
        .and_then(|trainer| trainer.get("charInstId"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if from_room > 0 {
        from_room
    } else {
        slot_chars.first().copied().unwrap_or(-1)
    }
}

pub(super) fn is_dispersed(state: &mut PlayerState, inst: i64) -> bool {
    let key = char_key(inst);
    state
        .get_f64(&["building", "chars", key.as_str(), "ap"])
        .is_some_and(|ap| ap <= 0.0)
}

fn set_seat_states(state: &mut PlayerState, slot: &str, phase: i64) -> RuleResult {
    for role in ["trainer", "trainee"] {
        let inst = state.get_i64_or_zero(&seat_path(slot, role, "charInstId"));
        let status = if inst > 0 { phase } else { SEAT_EMPTY };
        state.set_i64(&seat_path(slot, role, "state"), status)?;
    }
    Ok(())
}

pub(crate) fn mark_training_complete(state: &mut PlayerState, slot: &str) -> RuleResult {
    set_seat_states(state, slot, SEAT_COMPLETE)
}

fn clear_training_plan(state: &mut PlayerState, slot: &str) -> RuleResult {
    state.set_i64(&seat_path(slot, "trainee", "targetSkill"), -1)?;
    state.set_f64(&seat_path(slot, "trainee", "processPoint"), 0.0)?;
    state.set_f64(&seat_path(slot, "trainee", "speed"), 1.0)?;
    crate::ext::ext_remove(state, &["building", "trainingMaxPoint", slot])?;
    Ok(())
}

pub(super) fn reset_training_room_waiting(
    state: &mut PlayerState,
    slot: &str,
    now: i64,
) -> RuleResult {
    clear_training_plan(state, slot)?;
    set_seat_states(state, slot, SEAT_WAITING)?;
    state.set_i64(
        &[
            "building",
            "rooms",
            TRAINING_ROOMS_FIELD,
            slot,
            "lastUpdateTime",
        ],
        now,
    )?;
    Ok(())
}

pub(crate) fn reconcile_training_staffing(
    state: &mut PlayerState,
    package: &Package,
) -> RuleResult {
    if TRAINING_ASSIST.enabled(state) {
        let track_wisdom = training_wisdom_enabled(state);
        for (slot, room) in training_rooms(state).into_iter().flatten() {
            assistance::invalidate_changed_pair(state, &slot, &room)?;
            if track_wisdom {
                wisdom::validate_plan(state, package, &slot, &room)?;
            }
            reconcile_room_seats(state, &slot, &room)?;
            if track_wisdom {
                let current = state
                    .get(&["building", "rooms", TRAINING_ROOMS_FIELD, &slot])
                    .unwrap_or(Value::Null);
                wisdom::project(state, package, &slot, &current)?;
            }
        }
    }
    Ok(())
}

/// 房间工位是换班的共同事实来源；换教官时保留学员已经开始的训练。
fn reconcile_room_seats(state: &mut PlayerState, slot: &str, room: &Value) -> RuleResult {
    if state
        .get_str(&["building", "roomSlots", slot, "roomId"])
        .as_deref()
        != Some(TRAINING_ROOM_TYPE)
    {
        return Ok(());
    }
    let ids = room_chars(state, slot);
    let trainer = ids.first().copied().filter(|id| *id > 0).unwrap_or(-1);
    let trainee = ids.get(1).copied().filter(|id| *id > 0).unwrap_or(-1);
    let current = trainee_state(room);
    let keep_plan = matches!(current, SEAT_TRAINING | SEAT_COMPLETE);
    state.set_i64(&seat_path(slot, "trainer", "charInstId"), trainer)?;
    if !keep_plan && trainee != trainee_inst(room) {
        state.set_i64(&seat_path(slot, "trainee", "charInstId"), trainee)?;
        clear_training_plan(state, slot)?;
    }
    set_seat_states(state, slot, if keep_plan { current } else { SEAT_WAITING })
}

pub(super) fn write_training_start(
    state: &mut PlayerState,
    slot_id: &str,
    char_inst_id: i64,
    target_skill: i64,
    now: i64,
    training_seconds: i64,
) -> RuleResult {
    let speed = effective_training_speed(state, slot_id);
    state.set_i64(&seat_path(slot_id, "trainee", "charInstId"), char_inst_id)?;
    state.set_i64(&seat_path(slot_id, "trainee", "targetSkill"), target_skill)?;
    state.set_value(
        &seat_path(slot_id, "trainee", "processPoint"),
        Value::from(0.0),
    )?;
    state.set_value(&seat_path(slot_id, "trainee", "speed"), Value::from(speed))?;
    crate::ext::ext_set_i64(
        state,
        &["building", "trainingMaxPoint", slot_id],
        training_seconds,
    )?;
    if !state.contains(&[
        "building",
        "rooms",
        TRAINING_ROOMS_FIELD,
        slot_id,
        "trainer",
    ]) {
        state.set_i64(&seat_path(slot_id, "trainer", "charInstId"), -1)?;
    }
    set_seat_states(state, slot_id, SEAT_TRAINING)?;
    state.set_i64(
        &[
            "building",
            "rooms",
            TRAINING_ROOMS_FIELD,
            slot_id,
            "lastUpdateTime",
        ],
        now,
    )?;
    Ok(())
}

pub(crate) fn training_deadline(state: &mut PlayerState, inst: i64, index: i64) -> Option<i64> {
    let profile = ProfileRow::active(char_row(state, inst)?)?;
    profile
        .skills()?
        .get(usize::try_from(index).ok()?)?
        .field_i64("completeUpgradeTime")
}

pub(crate) fn translate_training_deadline(
    state: &mut PlayerState,
    slot: &str,
    seconds: i64,
) -> RuleResult {
    let room = some_or!(
        state.get(&["building", "rooms", TRAINING_ROOMS_FIELD, slot]),
        return Ok(())
    );
    if !matches!(trainee_state(&room), SEAT_TRAINING | SEAT_COMPLETE) {
        return Ok(());
    }
    let inst = trainee_inst(&room);
    let Some(index) = trainee_skill(&room) else {
        return Ok(());
    };
    let Some(mut edit) = training_skill(state, inst, index) else {
        return Ok(());
    };
    if let Some(ts) = edit
        .skill()
        .field_i64("completeUpgradeTime")
        .filter(|&ts| ts > 0)
    {
        edit.set_deadline(ts.saturating_sub(seconds).max(1));
        edit.save(state, inst)?;
    }
    Ok(())
}

/// 房间 speed 已包含在岗训练技能与中枢加成。
pub(super) fn effective_training_speed(state: &mut PlayerState, slot_id: &str) -> f64 {
    1.0 + state
        .get_f64(&[
            "building",
            "rooms",
            TRAINING_ROOMS_FIELD,
            slot_id,
            "buff",
            "speed",
        ])
        .unwrap_or(0.0)
}

pub(crate) fn remaining_training_seconds(total: f64, progress: f64, speed: f64) -> f64 {
    let remaining = crate::room::speed::stable_points(total - progress, total);
    crate::room::speed::work_ratio(remaining.max(0.0), speed)
}

pub(crate) fn refresh_training_speeds(state: &mut PlayerState, now: i64) -> RuleResult<usize> {
    let rooms = some_or!(training_rooms(state), return Ok(0));
    let mut changed = 0;
    for (slot_id, room) in rooms {
        if trainee_state(&room) != SEAT_TRAINING {
            continue;
        }
        let speed = effective_training_speed(state, &slot_id).max(0.01);
        let trainee = room.field_object("trainee");
        let current = trainee
            .and_then(|trainee| trainee.get("speed"))
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN);
        if (current - speed).abs() > 1e-9 {
            state.set_value(&seat_path(&slot_id, "trainee", "speed"), Value::from(speed))?;
            changed += 1;
        }
        if now > 0 {
            let inst = trainee_inst(&room);
            let skill = trainee_skill(&room).unwrap_or(-1);
            let process = trainee
                .and_then(|trainee| trainee.get("processPoint"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let max_point =
                crate::ext::ext_get(state, &["building", "trainingMaxPoint", slot_id.as_str()])
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0);
            if inst > 0 && skill >= 0 && max_point > 0.0 {
                let seconds = remaining_training_seconds(max_point, process, speed);
                let eta = now.saturating_add(seconds.ceil() as i64);
                let Some(mut edit) = training_skill(state, inst, skill) else {
                    continue;
                };
                if edit.skill().field_i64("completeUpgradeTime") == Some(eta) {
                    continue;
                }
                edit.set_deadline(eta);
                if edit.save(state, inst)? {
                    changed += 1;
                }
            }
        }
    }
    Ok(changed)
}
