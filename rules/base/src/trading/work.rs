use super::orders::{generate_order, trade_order_traits};
use super::*;

pub(super) struct TradeWork {
    pub(super) level: i64,
    pub(super) limit: i64,
    stock_len: usize,
    pub(super) max_point: i64,
    pub(super) point: Option<f64>,
    pub(super) bonus: f64,
}

impl TradeWork {
    pub(super) fn read(state: &mut PlayerState, constants: &TradingConstants, slot: &str) -> Option<Self> {
        if state.get_i64(&tr_path(slot, "state")) != Some(1) {
            return None;
        }
        // 缺少队列或时间模型时不补单。
        let (level, limit) = constants.station_level_and_limit(state, slot);
        if level == 0 {
            return None;
        }
        Some(Self {
            level,
            limit,
            stock_len: state.array_len(&tr_path(slot, "stock"))?,
            max_point: state.get_i64(&tr_next_path(slot, "maxPoint")).filter(|n| *n > 0)?,
            point: state.get_f64(&tr_next_path(slot, "processPoint")),
            bonus: state.get_f64(&["building", "rooms", "TRADING", slot, "buff", "speed"]).unwrap_or_default(),
        })
    }

    pub(super) fn full(&self) -> bool {
        self.stock_len as i64 >= self.limit
    }

    pub(super) fn has_stock_array(state: &mut PlayerState, slot: &str) -> bool {
        state.object_row(&["building", "rooms", "TRADING", slot])
            .is_some_and(|row| row.array_json("stock").is_some())
    }

    pub(super) fn remaining(&self) -> f64 {
        stored_trading_remaining(self.point.unwrap_or_default(), self.max_point)
    }

    pub(super) fn advance(
        self,
        state: &mut PlayerState,
        constants: &TradingConstants,
        package: Option<&Package>,
        slot: &str,
        now: i64,
        drones: Option<f64>,
    ) -> RuleResult<TradingAccrual> {
        let mut out = TradingAccrual::default();
        let (mut pending, mut ceiling) = trading_order_ids(state, slot);
        let fixed = fixed_orders_enabled(state);
        let mut plan = fixed_order(state, slot, pending);
        let strategy = state.get_str(&tr_path(slot, "strategy"));
        if strategy.as_deref() == Some("O_DIAMOND") && constants.diamond_rate.is_none() && plan.is_none() {
            return Ok(out);
        }
        let mut speed = order_rate(plan.as_ref(), self.bonus);
        let mut remaining = self.remaining();
        let mut max = self.max_point;
        let last = state.get_i64(&tr_path(slot, "lastUpdateTime")).unwrap_or(now);
        let elapsed = now.saturating_sub(last).max(0) as f64;
        let point_path = tr_next_path(slot, "processPoint");
        let speed_path = tr_next_path(slot, "speed");

        // 官服 1373、1379、1385 加速完成时仍显示原单，随后 sync 才入队。
        if let Some(points) = drones {
            state.set_f64(&point_path, stable_points(remaining - points, max as f64).max(0.0))?;
            state.set_i64(&tr_path(slot, "lastUpdateTime"), now.max(last))?;
            out.rooms_advanced = 1;
            return Ok(out);
        }
        // 未跨订单边界的自然推进只写标量，不能把整个订单队列放进 delta。
        {
            let mut changed = false;
            if self.point.unwrap_or_default() != remaining {
                changed |= state.set_f64(&point_path, remaining)?;
            }
            changed |= state.set_i64(&tr_next_path(slot, "order"), pending)?;
            if self.full() {
                if remaining <= 0.0 {
                    changed |= state.set_f64(&point_path, max as f64)?;
                }
                changed |= state.set_i64(&tr_path(slot, "lastUpdateTime"), now.max(last))?;
                changed |= state.set_i64(&tr_path(slot, "completeWorkTime"), -1)?;
                changed |= state.set_f64(&speed_path, speed)?;
                out.rooms_advanced = usize::from(changed);
                return Ok(out);
            }
            let progressed = stable_points(remaining - elapsed * speed, max as f64);
            let needs_plan = fixed && remaining == max as f64 && plan.is_none();
            if (elapsed == 0.0 && remaining > 0.0) || (progressed > 0.0 && !needs_plan) {
                if elapsed > 0.0 {
                    state.set_f64(&point_path, progressed)?;
                    state.set_i64(&tr_path(slot, "lastUpdateTime"), now)?;
                    changed = true;
                }
                if state.get_f64(&speed_path) != Some(speed) {
                    changed |= state.set_f64(&speed_path, speed)?;
                }
                out.rooms_advanced = usize::from(changed);
                return Ok(out);
            }
        }

        let Some(Value::Array(mut stock)) = state.get(&tr_path(slot, "stock")) else { return Ok(out) };
        let Some(Value::Object(mut next)) = state.get(&tr_path(slot, "next")) else { return Ok(out) };
        let uid = state.get_i64_or_zero(&status_path("uid"));
        let traits = trade_order_traits(state, package, slot);
        let generate = |id, points: &mut i64, lock| generate_order(
            uid, id, self.level, strategy.as_deref().unwrap_or("O_GOLD"), traits, constants, points, lock,
        );
        let mut seconds = elapsed;
        if !fixed {
            remaining -= seconds * speed;
        }
        while (stock.len() as i64) < self.limit {
            if fixed {
                if plan.is_none() && remaining == max as f64 {
                    let Some(order) = generate(pending, &mut max, true) else { break };
                    plan = Some(order);
                    remaining = max as f64;
                    speed = order_rate(plan.as_ref(), self.bonus);
                }
                let left = stable_points(remaining - seconds * speed, max as f64);
                if left > 0.0 {
                    remaining = left;
                    break;
                }
                seconds -= work_ratio(remaining, speed).max(0.0).ceil();
            } else if remaining > 0.0 {
                break;
            }
            // 导入时已在计时且未锁定的订单沿用旧生成规则。
            let Some(order) = plan.take().or_else(|| generate(pending, &mut max, false)) else { break };
            stock.push(order);
            out.orders_generated += 1;
            ceiling = ceiling.saturating_add(1);
            pending = ceiling;
            if fixed {
                remaining = max as f64;
                // 恰好完工时先重算心情和暖机，下一段再锁定新单。
                if seconds <= 0.0 {
                    break;
                }
            } else {
                remaining += max as f64;
            }
        }
        if stock.len() as i64 >= self.limit {
            remaining = max as f64;
        }
        state.set_i64(&tr_path(slot, "lastUpdateTime"), now.max(last))?;
        out.rooms_advanced = 1;
        if fixed {
            if let Some(plan) = plan {
                crate::ext::ext_set(state, &pending_path(slot), plan)?;
            } else {
                crate::ext::ext_remove(state, &pending_path(slot))?;
            }
        }
        if fixed || next.get("speed").and_then(Value::as_f64) != Some(speed) {
            next.insert("speed".to_owned(), json!(speed));
        }
        next.insert("order".to_owned(), json!(pending));
        next.insert("processPoint".to_owned(), json!(remaining));
        next.insert("maxPoint".to_owned(), json!(max));
        state.set_value(&tr_path(slot, "next"), Value::Object(next))?;
        state.set_value(&tr_path(slot, "stock"), Value::Array(stock))?;
        Ok(out)
    }
}

pub(crate) fn next_order_completion(
    state: &mut PlayerState, constants: &TradingConstants, cursor: i64,
) -> Option<i64> {
    let mut next = None;
    for slot in state.object_keys(&["building", "rooms", "TRADING"])? {
        let Some(work) = TradeWork::read(state, constants, &slot) else { continue };
        if work.full() || !TradeWork::has_stock_array(state, &slot) {
            continue;
        }
        let point = work.point.map_or(work.max_point as f64, |_| work.remaining());
        let speed = current_order_rate(state, &slot, work.bonus);
        let last = state.get_i64(&tr_path(&slot, "lastUpdateTime")).unwrap_or(cursor);
        let at = crate::accrue::production_boundary(last, cursor, point, speed);
        next = Some(next.map_or(at, |prev: i64| prev.min(at)));
    }
    next
}

pub fn accrue_trading_with_package(
    state: &mut PlayerState,
    constants: &TradingConstants,
    package: Option<&Package>,
    now: i64,
) -> RuleResult<TradingAccrual> {
    let mut out = TradingAccrual::default();
    let staffing = PRODUCTION_IDLE.enabled(state);
    for slot in state.object_keys(&["building", "rooms", "TRADING"]).unwrap_or_default() {
        if staffing && refresh_staffing(state, &slot, now)? {
            out.rooms_advanced += 1;
        }
        if state.get_str(&["building", "roomSlots", &slot, "roomId"]).as_deref() != Some("TRADING") {
            continue;
        }
        if let Some(work) = TradeWork::read(state, constants, &slot) {
            let accrued = work.advance(state, constants, package, &slot, now, None)?;
            out.rooms_advanced += accrued.rooms_advanced;
            out.orders_generated += accrued.orders_generated;
        }
    }
    Ok(out)
}

/// 调用方须先推进自然生产。加速仅作用于当前订单，成品仍须正常交付。
pub fn accelerate_production(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_id: &str,
    order_id: i64,
    cost: Option<i64>,
    now: i64,
    package: Option<&dtnext_data::Package>,
) -> RuleResult<AccelerateOutcome> {
    let Some(work) = TradeWork::read(state, constants, slot_id) else {
        return Ok(AccelerateOutcome::default());
    };
    let Some(requested) = cost.filter(|value| *value > 0) else {
        return Ok(AccelerateOutcome::default());
    };
    let speed = 1.0 + work.bonus;
    if work.full() || !TradeWork::has_stock_array(state, slot_id)
        || state.get_i64(&tr_next_path(slot_id, "order")) != Some(order_id)
        || !speed.is_finite() || speed <= 0.0
    {
        return Ok(AccelerateOutcome::default());
    }
    if constants.diamond_rate.is_none()
        && state.get_str(&tr_path(slot_id, "strategy")).as_deref() == Some("O_DIAMOND")
        && fixed_order(state, slot_id, order_id).is_none()
    {
        return Ok(AccelerateOutcome::default());
    }
    let remaining = work.remaining();
    if remaining <= 0.0 {
        return Ok(AccelerateOutcome::default());
    }
    let charge = match crate::accrue::DroneCharge::plan(state, remaining, constants.drone_unit(), Some(requested)) {
        Ok(charge) => charge,
        Err(drone_cost) => return Ok(AccelerateOutcome { drone_cost, ..Default::default() }),
    };
    let extra = if charge.finishes { remaining } else { charge.work };
    work.advance(state, constants, package, slot_id, now, Some(extra))?;
    if charge.finishes {
        state.set_i64(&tr_path(slot_id, "completeWorkTime"), now)?;
        state.set_i64(&["event", "building"], now)?;
    }
    charge.spend(state)?;
    Ok(AccelerateOutcome {
        applied: true,
        drone_cost: charge.cost,
        gains: Vec::new(),
    })
}

pub fn accelerate_order(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_id: &str,
    order_id: i64,
    cost: Option<i64>,
    now: i64,
    package: Option<&dtnext_data::Package>,
) -> RuleResult<AccelerateOutcome> {
    let outcome = accelerate_production(state, constants, slot_id, order_id, cost, now, package)?;
    if let (true, Some(package)) = (outcome.applied, package) {
        crate::mission::on_accelerate_order(state, package)?;
    }
    Ok(outcome)
}
