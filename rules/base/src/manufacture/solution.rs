use super::settlement::collect_room;
use super::*;

pub(super) fn write_plan(
    state: &mut PlayerState, slot_id: &str, ts: i64, plan: Option<(&str, i64)>, keep_progress: bool,
) -> RuleResult {
    let (formula_id, count) = plan.unwrap_or(("", 0));
    let running = count > 0 && !paused_for_staffing(state, slot_id);
    set_field(state, slot_id, "state", i64::from(running))?;
    state.set_value(&path(slot_id, "formulaId"), Value::from(formula_id))?;
    set_field(state, slot_id, "lastUpdateTime", ts)?;
    set_field(state, slot_id, "completeWorkTime", -1)?;
    set_field(state, slot_id, "remainSolutionCnt", count)?;
    set_field(state, slot_id, "outputSolutionCnt", 0)?;
    if !keep_progress {
        set_process_point(state, slot_id, 0.0)?;
        work_time::clear(state, slot_id)?;
    }
    Ok(())
}

/// 更换制造方案的结果（对应客户端响应的 change 字段，抓包恒 false）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChangeSolutionOutcome {
    pub found: bool,
    pub accepted: bool,
    pub settlement: SettleOutcome,
}

/// PC 用空配方和零份量表示取消排产。
pub fn change_manufacture_solution(
    player: &mut PlayerState,
    package: Option<&Package>,
    formulas: &HashMap<String, ManufactFormula>,
    room_slot_id: &str,
    target_formula_id: &str,
    solution_count: i64,
    input_capacity: i64,
    ts: i64,
) -> RuleResult<ChangeSolutionOutcome> {
    // 切换失败须一并撤销收货、退款和时间推进。
    let mut staged = player.fork();
    let state = &mut staged;
    let mut out = ChangeSolutionOutcome::default();
    if state.get(&path(room_slot_id, "state")).is_none()
        || state.get_str(&["building", "roomSlots", room_slot_id, "roomId"]).as_deref() != Some("MANUFACTURE")
    {
        return Ok(out);
    }
    out.found = true;
    let cancel = target_formula_id.is_empty() && solution_count == 0;
    let count = solution_count.clamp(0, input_capacity.max(1));
    let same = state.get_str(&path(room_slot_id, "formulaId")).as_deref() == Some(target_formula_id);
    let had_prepaid = has_manufacture_reservation(state, room_slot_id);
    let target = if cancel {
        None
    } else {
        let target = if same && had_prepaid {
            formula_for(state, formulas, room_slot_id)?
        } else {
            let checked = formulas.get(target_formula_id).filter(|target| {
                crate::formula_unlock::requirements_satisfied(state, &target.require_rooms, &target.require_stages)
            });
            checked.cloned()
        };
        let Some(target) = target else { return Ok(out); };
        if count == 0 {
            return Ok(out);
        }
        Some(target)
    };
    out.settlement.rooms = 1;
    collect_room(state, formulas, room_slot_id, ts, &mut out.settlement)?;
    let old = reservation::read(state, room_slot_id)?;
    let has_remaining = state.get_i64_or_zero(&path(room_slot_id, "remainSolutionCnt")) > 0;
    // 未记录预付的旧排产仅在续做同一配方时沿用收货扣料。
    let continue_unreserved = same && has_remaining && !had_prepaid;
    let new = match target.as_ref() {
        Some(formula) if !continue_unreserved && formula.has_costs() => {
            Some(reservation::Reservation::new(formula, count)?)
        }
        _ => None,
    };
    if !reservation::exchange(state, old.as_ref(), new.as_ref())? {
        return Ok(ChangeSolutionOutcome { found: true, ..ChangeSolutionOutcome::default() });
    }
    // 同配方改份数不重开正在加工的一份，免费配方没有预付记录。
    let plan = (!cancel).then_some((target_formula_id, count));
    write_plan(state, room_slot_id, ts, plan, same && !cancel && has_remaining)?;
    if let Some(entry) = new.as_ref() {
        reservation::write(state, room_slot_id, entry)?;
    } else if old.is_some() {
        reservation::clear(state, room_slot_id)?;
    }
    out.settlement.record(state, package, ts)?;
    *player = staged;
    out.accepted = true;
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AccelerateSolutionOutcome {
    pub applied: bool,
    pub slot_id: String,
    pub drone_cost: i64,
    pub produced: i64,
    pub remain: i64,
    pub labor_left: i64,
}

/// 省略数量只完成当前一份，显式零或负数不扣费。
pub fn accelerate_solution(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    cost: Option<i64>,
    reduce_time_unit: i64,
    ts: i64,
) -> RuleResult<AccelerateSolutionOutcome> {
    let mut out = AccelerateSolutionOutcome {
        slot_id: slot_id.to_string(),
        ..AccelerateSolutionOutcome::default()
    };
    if state.get_i64(&path(slot_id, "state")) != Some(1) {
        return Ok(out);
    }
    let formula = some_or!(formula_for(state, formulas, slot_id)?, return Ok(out));
    if paused_for_staffing(state, slot_id) || formula.cost_point <= 0 || cost.is_some_and(|n| n <= 0) {
        return Ok(out);
    }
    accrue_manufacture_with(state, &formula, slot_id, ts)?;
    let work = formula.pending(state, slot_id, ts);
    if work.limit <= 0 {
        return Ok(out);
    }
    let target = if cost.is_some() { work.limit } else { 1 };
    let left = formula.work_left(target, work.progress);
    let Ok(charge) = crate::accrue::DroneCharge::plan(state, left, reduce_time_unit.max(1), cost) else {
        return Ok(out);
    };
    let points = formula.cost_point as f64;
    let total = work.progress + charge.work;
    let produced = (work_ratio(total, points).floor() as i64).clamp(0, target);
    let next = if produced == work.limit || cost.is_none() {
        0.0
    } else {
        stable_points(total - produced as f64 * points, total).max(0.0)
    };
    let output = state.get_i64_or_zero(&path(slot_id, "outputSolutionCnt"))
        .checked_add(produced).or_internal("制造产出数量溢出")?;
    out.labor_left = charge.spend(state)?;
    work_time::advance(state, slot_id, &formula, produced, 0.0, 0.0)?;
    let accrual = store_progress(state, slot_id, next, produced, work.remain, output)?;
    set_field(state, slot_id, "lastUpdateTime", ts)?;
    if produced == work.limit {
        set_field(state, slot_id, "completeWorkTime", ts)?;
        state.set_i64(&["event", "building"], ts)?;
    }
    out.applied = true;
    out.drone_cost = charge.cost;
    out.produced = produced;
    out.remain = accrual.remain_solution_cnt;
    Ok(out)
}
