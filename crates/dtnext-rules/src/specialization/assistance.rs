use super::{has_time_reduction, room_chars, trainee_inst, trainer_inst};
use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64};
use crate::RuleError;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const ENABLED: &[&str] = &["building", "trainingAssistSince"];
const QUALIFY_SECONDS: f64 = 5.0 * 3600.0;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct Assistance {
    trainer: i64,
    trainee: i64,
    seconds: f64,
}

pub fn training_assist_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, ENABLED).is_some()
}

pub fn enable_training_assist(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, ENABLED, now)?;
    Ok(())
}

fn path(slot: &str) -> [&str; 3] {
    ["building", "trainingAssist", slot]
}

fn read(state: &mut PlayerState, slot: &str) -> Option<Assistance> {
    serde_json::from_value(ext_get(state, &path(slot))?).ok()
}

pub(super) fn pair(state: &mut PlayerState, slot: &str, room: &Value) -> Option<(i64, i64)> {
    if state
        .get_str(&["building", "roomSlots", slot, "roomId"])
        .as_deref()
        != Some("TRAINING")
    {
        return None;
    }
    let chars = room_chars(state, slot);
    let (trainer, trainee) = (trainer_inst(room, &chars), trainee_inst(room));
    (trainer > 0 && trainee > 0 && chars.starts_with(&[trainer, trainee]))
        .then_some((trainer, trainee))
}

pub(super) fn clear(state: &mut PlayerState, slot: &str) -> Result<(), RuleError> {
    ext_remove(state, &path(slot))?;
    Ok(())
}

pub(super) fn invalidate_changed_pair(
    state: &mut PlayerState,
    slot: &str,
    room: &Value,
) -> Result<(), RuleError> {
    if let Some(saved) = read(state, slot) {
        if pair(state, slot, room) != Some((saved.trainer, saved.trainee)) {
            clear(state, slot)?;
        }
    }
    Ok(())
}

/// 只累计实际在训的区间，截到完成点；导入档未知的历史协助不追补。
pub(crate) fn accrue_assistance(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    room: &Value,
    (from, through): (f64, f64),
) -> Result<(), RuleError> {
    let Some(enabled_at) = ext_get_i64(state, ENABLED) else {
        return Ok(());
    };
    let elapsed = through - from.max(enabled_at as f64);
    if elapsed <= 0.0 {
        return Ok(());
    }
    let previous = read(state, slot);
    let Some((trainer, trainee)) = pair(state, slot, room) else {
        return clear(state, slot);
    };
    let same = previous.filter(|saved| (saved.trainer, saved.trainee) == (trainer, trainee));
    if same.is_some_and(|saved| saved.seconds >= QUALIFY_SECONDS) {
        return Ok(());
    }
    if !has_time_reduction(state, package, trainer) {
        return clear(state, slot);
    }
    let seconds = (same.map_or(0.0, |saved| saved.seconds) + elapsed).min(QUALIFY_SECONDS);
    let saved = Assistance {
        trainer,
        trainee,
        seconds,
    };
    ext_set(state, &path(slot), serde_json::json!(saved))?;
    Ok(())
}

pub(super) fn consume_reduction(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    room: &Value,
    trainee: i64,
) -> Result<f64, RuleError> {
    let eligible = read(state, slot).is_some_and(|saved| {
        saved.seconds >= QUALIFY_SECONDS
            && saved.trainee == trainee
            && pair(state, slot, room) == Some((saved.trainer, saved.trainee))
            && has_time_reduction(state, package, saved.trainer)
    });
    clear(state, slot)?;
    Ok(if eligible { 0.5 } else { 0.0 })
}
