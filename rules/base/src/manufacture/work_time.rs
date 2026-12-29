use super::*;
use crate::ext::{ext_read, ext_remove, ext_write};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct WorkTime {
    ready: f64,
    partial: f64,
}

fn key(slot: &str) -> [&str; 3] {
    ["building", "manufactureTime", slot]
}

fn read(state: &mut PlayerState, slot: &str, cost: i64) -> RuleResult<WorkTime> {
    if let Some(time) = ext_read(state, &key(slot))? {
        return Ok(time);
    }
    // 导入档未记录各班工时，只对接管前的存量沿用当时效率估算。
    let speed = production_speed(state, slot);
    let stored = state.get_i64_or_zero(&path(slot, "outputSolutionCnt"));
    Ok(WorkTime {
        ready: if speed > 0.0 { stored as f64 * cost as f64 / speed } else { 0.0 },
        partial: if speed > 0.0 { process_point(state, slot) / speed } else { 0.0 },
    })
}

// getAssistReport 1066 中四份双芯片只用 3 秒。无人机增加进度，不增加自然开工时间。
pub(super) fn advance(
    state: &mut PlayerState, slot: &str, formula: &ManufactFormula,
    produced: i64, seconds: f64, tail: f64,
) -> RuleResult {
    let mut time = read(state, slot, formula.cost_point)?;
    time.partial += seconds;
    let tail_seconds = if produced > 0 {
        tail.min(seconds)
    } else {
        state.get_f64(&path(slot, "tailTime")).unwrap_or_default() + seconds
    };
    state.set_f64(&path(slot, "tailTime"), (tail_seconds * 100_000.0).round() / 100_000.0)?;
    let bonus = production_speed(state, slot) - 1.0;
    let saved = stable_points(seconds * bonus, seconds).trunc() as i64;
    if saved != 0 {
        let previous = state.get_i64_or_zero(&path(slot, "saveTime"));
        set_field(state, slot, "saveTime", previous + saved)?;
    }
    if produced > 0 {
        time.ready += time.partial - tail_seconds;
        time.partial = tail_seconds;
    }
    ext_write(state, &key(slot), &time)?;
    Ok(())
}

pub(super) fn collect(
    state: &mut PlayerState, slot: &str, cost: i64, batches: i64, harvested: i64,
) -> RuleResult<i64> {
    let mut time = read(state, slot, cost)?;
    let seconds = time.ready * batches as f64 / harvested as f64;
    time.ready = 0.0;
    ext_write(state, &key(slot), &time)?;
    Ok(seconds.round() as i64)
}

pub(super) fn clear(state: &mut PlayerState, slot: &str) -> RuleResult {
    reset_display(state, slot)?;
    ext_remove(state, &key(slot))?;
    Ok(())
}

pub(super) fn reset_display(state: &mut PlayerState, slot: &str) -> RuleResult {
    set_field(state, slot, "saveTime", 0)?;
    set_field(state, slot, "tailTime", 0)
}
