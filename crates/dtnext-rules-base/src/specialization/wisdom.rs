use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};
use super::{assistance, is_dispersed, training_rooms, wisdom_points, wisdom_profession, WISDOM_CAP};
use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64};
use crate::RuleError;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

const ENABLED: &[&str] = &["building", "trainingWisdomSince"];

pub fn training_wisdom_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, ENABLED).is_some()
}

pub fn enable_training_wisdom(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    ext_set_i64(state, ENABLED, now)?;
    // 旧存档的房间积分只能归到启用时可确认的协助员，不倒推完训资格。
    for (slot, room) in training_rooms(state).into_iter().flatten() {
        if let Some(trainer) = seated_trainer(state, package, &slot, &room) {
            let imported = wisdom_points(&room).clamp(0, cap(package));
            let carried = points(state, trainer).max(imported);
            set_points(state, trainer, carried)?;
        }
    }
    Ok(())
}

pub(super) fn cap(package: &Package) -> i64 {
    package
        .root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)
        .and_then(|root| root.i64("TrainingBonusMax"))
        .filter(|v| *v > 0)
        .unwrap_or(WISDOM_CAP)
}

pub(super) fn points(state: &mut PlayerState, trainer: i64) -> i64 {
    ext_get_i64(state, &["building", "trainingWisdom", &trainer.to_string()]).unwrap_or(0)
}

fn set_points(state: &mut PlayerState, trainer: i64, points: i64) -> Result<(), RuleError> {
    ext_set_i64(state, &["building", "trainingWisdom", &trainer.to_string()], points)?;
    Ok(())
}

fn seated_trainer(state: &mut PlayerState, package: &Package, slot: &str, room: &Value) -> Option<i64> {
    let trainer = room["trainer"]["charInstId"].as_i64().filter(|id| *id > 0)?;
    let ids = super::room_chars(state, slot);
    (ids.first() == Some(&trainer) && wisdom_profession(state, package, trainer).is_some())
        .then_some(trainer)
}

fn plan_path(slot: &str) -> [&str; 3] {
    ["building", "trainingWisdomPlan", slot]
}

pub(super) fn cancel_plan(state: &mut PlayerState, slot: &str) -> Result<(), RuleError> {
    ext_remove(state, &plan_path(slot))?;
    Ok(())
}

pub(super) fn start_plan(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    room: &Value,
    trainee: i64,
    level: i64,
) -> Result<(), RuleError> {
    let eligible = assistance::pair(state, slot, room).filter(|(trainer, student)| {
        *student == trainee
            && !is_dispersed(state, *trainer)
            && wisdom_profession(state, package, *trainer).is_some()
    });
    if let Some((trainer, trainee)) = eligible {
        ext_set(state, &plan_path(slot), json!([trainer, trainee, level]))?;
    } else {
        cancel_plan(state, slot)?;
    }
    Ok(())
}

fn qualified(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    room: &Value,
    plan: &Value,
) -> Option<(i64, i64)> {
    let (trainer, trainee) = assistance::pair(state, slot, room)?;
    let level = plan[2].as_i64().filter(|level| (1..=3).contains(level))?;
    (plan[0].as_i64() == Some(trainer)
        && plan[1].as_i64() == Some(trainee)
        && !is_dispersed(state, trainer)
        && wisdom_profession(state, package, trainer).is_some())
        .then_some((trainer, level))
}

pub(super) fn validate_plan(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    room: &Value,
) -> Result<(), RuleError> {
    if let Some(plan) = ext_get(state, &plan_path(slot)) {
        if super::trainee_state(room) != super::SEAT_TRAINING || qualified(state, package, slot, room, &plan).is_none() {
            cancel_plan(state, slot)?;
        }
    }
    Ok(())
}

/// 在状态从在训变成待领取前，按本区间的协助者和心情一次性加点。
pub(crate) fn settle_assistance(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    room: &Value,
) -> Result<(), RuleError> {
    if !training_wisdom_enabled(state) {
        return Ok(());
    }
    if let Some(plan) = ext_get(state, &plan_path(slot)) {
        if let Some((trainer, level)) = qualified(state, package, slot, room, &plan) {
            let value = points(state, trainer).saturating_add(level).min(cap(package));
            set_points(state, trainer, value)?;
        }
        cancel_plan(state, slot)?;
    }
    Ok(())
}

pub(super) fn consume(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    room: &Value,
    trainer: i64,
) -> Result<(), RuleError> {
    set_points(state, trainer, 0)?;
    project(state, package, slot, room)
}

pub(super) fn project(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    room: &Value,
) -> Result<(), RuleError> {
    let trainer = seated_trainer(state, package, slot, room);
    if trainer.is_none() && room["buff"]["reduceTimeBd"].is_null() {
        return Ok(());
    }
    let count = trainer.map_or(0, |trainer| points(state, trainer).clamp(0, cap(package)));
    let enabled = count >= cap(package) && trainer.is_some_and(|trainer| !is_dispersed(state, trainer));
    let path = |field| ["building", "rooms", "TRAINING", slot, "buff", "reduceTimeBd", field];
    state.set_i64(&path("cnt"), count)?;
    state.set_value(&path("activated"), json!(enabled))?;
    for legacy in ["reset", "fulltime"] {
        state.remove_value(&path(legacy))?;
    }
    Ok(())
}
