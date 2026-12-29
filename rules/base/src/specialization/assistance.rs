use crate::timeline::ActivationFlag;
use super::{
    is_dispersed, room_chars, trainee_inst, trainer_inst, TRAINING_ROOMS_FIELD, TRAINING_ROOM_TYPE,
};
use crate::skills::Operator;
use dtnext_rules_core::character::{char_key, char_profession, char_row, ProfileRow};
use crate::ext::{ext_read, ext_remove, ext_write};
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};

pub const TRAINING_ASSIST: ActivationFlag = ActivationFlag(&["building", "trainingAssistSince"]);

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Reduction {
    pub qualify_seconds: i64,
    pub fraction: f64,
}

fn parse_reduction(description: &str) -> Option<Reduction> {
    let (hours, rest) = description.strip_prefix("进驻训练室单次协助一名干员训练时长达<@cc.vup>")?
        .split_once("</>小时，则该名干员下次训练所需时间<@cc.vup>-")?;
    let percent = rest.strip_suffix("%</>（任意一方离开训练室时，效果消失）")?;
    let digits = |value: &str| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(hours) || !percent.split_once('.').map_or_else(
        || digits(percent), |(whole, fraction)| digits(whole) && digits(fraction),
    ) { return None; }
    let qualify_seconds = hours.parse::<i64>().ok()?.checked_mul(3_600)?;
    let fraction = percent.parse::<f64>().ok()? / 100.0;
    (qualify_seconds > 0 && fraction > 0.0 && fraction <= 1.0)
        .then_some(Reduction { qualify_seconds, fraction })
}

pub(super) fn reduction_for(
    state: &mut PlayerState, package: &Package, trainer: i64, trainee: i64,
) -> Option<Reduction> {
    if trainer <= 0 { return None; }
    let operator = Operator::read(state, &char_key(trainer))?;
    let buffs = operator.buffs(package, TRAINING_ROOM_TYPE, false);
    let mut candidates = buffs.iter().filter(|buff| buff.family().is("train_spd_reduceTime")).peekable();
    candidates.peek()?;
    let student = ProfileRow::active(char_row(state, trainee)?)?;
    let profession = char_profession(package, student.id())?;
    let mut eligible = candidates.filter(|buff| buff.targets.is_empty() || buff.targets.contains(&profession))
        .map(|buff| parse_reduction(&buff.description));
    let rule = eligible.next()??;
    eligible.all(|other| other == Some(rule)).then_some(rule)
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct Assistance {
    trainer: i64,
    trainee: i64,
    seconds: f64,
}

fn path(slot: &str) -> [&str; 3] {
    ["building", "trainingAssist", slot]
}

fn progress_path(slot: &str) -> [&str; 7] {
    ["building", "rooms", TRAINING_ROOMS_FIELD, slot, "buff", "reduce", "progress"]
}

pub(super) fn reset_progress(state: &mut PlayerState, slot: &str) -> RuleResult {
    state.set_i64(&progress_path(slot), 0)?;
    Ok(())
}

pub(super) fn pair(state: &mut PlayerState, slot: &str, room: &Value) -> Option<(i64, i64)> {
    if state
        .get_str(&["building", "roomSlots", slot, "roomId"])
        .as_deref()
        != Some(TRAINING_ROOM_TYPE)
    {
        return None;
    }
    let chars = room_chars(state, slot);
    let (trainer, trainee) = (trainer_inst(room, &chars), trainee_inst(room));
    (trainer > 0 && trainee > 0 && chars.starts_with(&[trainer, trainee]))
        .then_some((trainer, trainee))
}

pub(super) fn clear(state: &mut PlayerState, slot: &str) -> RuleResult {
    ext_remove(state, &path(slot))?;
    Ok(())
}

pub(super) fn invalidate_changed_pair(state: &mut PlayerState, slot: &str, room: &Value) -> RuleResult {
    let current = pair(state, slot, room);
    if current.is_none() && room["buff"]["reduce"]["progress"].as_i64().is_some_and(|s| s > 0) {
        reset_progress(state, slot)?;
    }
    if let Some(saved) = ext_read::<Assistance>(state, &path(slot))? {
        if current != Some((saved.trainer, saved.trainee)) {
            clear(state, slot)?;
        }
    }
    Ok(())
}

pub(crate) fn accrue_assistance(
    state: &mut PlayerState,
    package: Option<&Package>,
    slot: &str,
    room: &Value,
    (from, through): (f64, f64),
) -> RuleResult {
    let (trainer, trainee) = some_or!(pair(state, slot, room), return clear(state, slot));
    let dispersed = is_dispersed(state, trainer);
    let seconds = (through - from) as i64;
    // 显示工时包含导入后的首段，减时资格只累计启用后的区间。
    if seconds > 0 && !dispersed {
        let progress = progress_path(slot);
        let key = char_key(trainer);
        let work = ["building", "chars", &key, "workTime"];
        let assisted = state.get_i64_or_zero(&progress).saturating_add(seconds);
        let worked = state.get_i64_or_zero(&work).saturating_add(seconds);
        state.set_i64(&progress, assisted)?;
        state.set_i64(&work, worked)?;
    }
    let Some(package) = package else { return Ok(()) };
    let enabled_at = some_or!(TRAINING_ASSIST.enabled_at(state), return Ok(()));
    let elapsed = through - from.max(enabled_at as f64);
    if elapsed <= 0.0 {
        return Ok(());
    }
    let previous = ext_read::<Assistance>(state, &path(slot))?;
    let same = previous.filter(|saved| (saved.trainer, saved.trainee) == (trainer, trainee));
    let Some(rule) = reduction_for(state, package, trainer, trainee) else { return clear(state, slot) };
    let threshold = rule.qualify_seconds as f64;
    if same.is_some_and(|saved| saved.seconds >= threshold) { return Ok(()); }
    if dispersed { return clear(state, slot); }
    let seconds = (same.map_or(0.0, |saved| saved.seconds) + elapsed).min(threshold);
    let saved = Assistance {
        trainer,
        trainee,
        seconds,
    };
    ext_write(state, &path(slot), &saved)?;
    Ok(())
}

pub(super) fn consume_reduction(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    room: &Value,
    trainee: i64,
) -> RuleResult<f64> {
    let reduction = ext_read::<Assistance>(state, &path(slot))?
        .filter(|saved| saved.trainee == trainee && !is_dispersed(state, saved.trainer)
            && pair(state, slot, room) == Some((saved.trainer, trainee)))
        .and_then(|saved| {
            let rule = reduction_for(state, package, saved.trainer, trainee)?;
            (saved.seconds >= rule.qualify_seconds as f64).then_some(rule.fraction)
        });
    clear(state, slot)?;
    Ok(reduction.unwrap_or(0.0))
}
