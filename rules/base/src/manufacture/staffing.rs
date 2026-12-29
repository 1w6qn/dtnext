use super::warehouse::warehouse_by_weight;
use super::*;

pub(crate) fn idle(
    state: &mut PlayerState, package: &Package, slot: &str, now: i64,
) -> RuleResult<bool> {
    if awaiting_stop(state, slot, now) {
        return Ok(false);
    }
    if state.get_i64(&path(slot, "state")) != Some(1)
        || state.get_i64_or_zero(&path(slot, "remainSolutionCnt")) <= 0
    {
        return Ok(true);
    }
    let weight = if let Some(entry) = reservation::read(state, slot)? {
        entry.formula().output_weight
    } else {
        state.get_str(&path(slot, "formulaId"))
            .and_then(|id| package.record(BUILDING_TABLE, MANUFACT_FORMULAS_FIELD, &id))
            .or_internal("生产中的制造站缺少对应配方")?
            .require_i64("Weight")?
    };
    Ok(warehouse_by_weight(state, slot, now, weight) == Some(0))
}

/// 只在满仓或排产耗尽时切段；下一段心情不再按工作费率扣除。
pub(crate) fn next_stop(
    state: &mut PlayerState, formulas: &HashMap<String, ManufactFormula>, cursor: i64,
) -> RuleResult<Option<i64>> {
    let mut next = None;
    for slot in state.object_keys(&["building", "rooms", "MANUFACTURE"]).unwrap_or_default() {
        let slot = slot.as_str();
        if state.get_i64(&path(slot, "state")) != Some(1) || paused_for_staffing(state, slot) {
            continue;
        }
        let Some(formula) = formula_for(state, formulas, slot)? else { continue };
        let work = formula.pending(state, slot, cursor);
        let speed = production_speed(state, slot);
        if work.limit <= 0 || formula.cost_point <= 0 || speed <= 0.0 {
            continue;
        }
        let last = state.get_i64(&path(slot, "lastUpdateTime")).unwrap_or(cursor);
        let points = formula.work_left(work.limit, work.progress);
        let stop = crate::accrue::production_boundary(last, cursor, points, speed);
        next = Some(next.map_or(stop, |at: i64| at.min(stop)));
    }
    Ok(next)
}

const STAFFING_TIMELINE: &[&str] = &["building", "manufactureStaffingSince"];

pub fn staffing_timeline_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, STAFFING_TIMELINE).is_some()
}

pub(crate) fn enable_staffing_timeline(state: &mut PlayerState, now: i64) -> RuleResult {
    crate::ext::ext_set_i64(state, STAFFING_TIMELINE, now)?;
    Ok(())
}

fn staffed(state: &mut PlayerState, slot_id: &str) -> bool {
    crate::room::room_members(state, slot_id).next().is_some()
}

// 官服 1489 加速后仍开工，下一次 1491 sync 才停工并结束心情消耗。
pub(crate) fn awaiting_stop(state: &mut PlayerState, slot: &str, now: i64) -> bool {
    state.get_i64(&path(slot, "completeWorkTime")) == Some(now)
        && state.get_i64(&path(slot, "lastUpdateTime")) == Some(now)
        && state.get_i64(&path(slot, "state")) == Some(1)
}

pub(crate) fn finish_accelerated(state: &mut PlayerState, now: i64) -> RuleResult {
    for slot in state.object_keys(&["building", "rooms", "MANUFACTURE"]).unwrap_or_default() {
        if awaiting_stop(state, &slot, now) {
            set_field(state, &slot, "state", 0)?;
            set_field(state, &slot, "completeWorkTime", -1)?;
        }
    }
    Ok(())
}

pub(crate) fn refresh_staffing_state(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    now: i64,
) -> RuleResult<bool> {
    if !staffing_timeline_enabled(state)
        || state.get_str(&["building", "roomSlots", slot_id, "roomId"]).as_deref() != Some("MANUFACTURE")
    {
        return Ok(false);
    }
    let current = some_or!(state.get_i64(&path(slot_id, "state")), return Ok(false));
    let staffed = staffed(state, slot_id);
    if staffed && awaiting_stop(state, slot_id, now) {
        return Ok(false);
    }
    let running = staffed && state.get_i64_or_zero(&path(slot_id, "remainSolutionCnt")) > 0
        && formula_for(state, formulas, slot_id)?
            .is_some_and(|formula| warehouse_available(state, &formula, slot_id, now) != Some(0));
    if !running {
        set_field(state, slot_id, "completeWorkTime", -1)?;
    }
    if running && current == 1 {
        return Ok(false);
    }
    let anchor = state.get_i64(&path(slot_id, "lastUpdateTime")).unwrap_or(now).max(now);
    set_field(state, slot_id, "lastUpdateTime", anchor)?;
    Ok(state.set_i64(&path(slot_id, "state"), i64::from(running))?)
}

pub(crate) fn paused_for_staffing(state: &mut PlayerState, slot_id: &str) -> bool {
    staffing_timeline_enabled(state) && !staffed(state, slot_id)
}
