use super::orders::{generate_order, trade_order_traits};
use super::*;

pub(super) fn pending_path(slot: &str) -> [&str; 3] {
    ["building", "pendingTrade", slot]
}

pub(super) fn fixed_order(state: &mut PlayerState, slot: &str, id: i64) -> Option<Value> {
    if !fixed_orders_enabled(state) {
        return None;
    }
    crate::ext::ext_get(state, &pending_path(slot))
        .filter(|order| order["instId"].as_i64() == Some(id))
}

pub(super) struct GoldOpeningWork {
    pub(super) point: f64,
    pub(super) max: i64,
}

impl GoldOpeningWork {
    pub(super) fn read(room: &Value, start: i64) -> Option<Self> {
        // 未来的房间锚点只会推迟生产，换班不会把它提前。
        if room["strategy"].as_str() != Some("O_GOLD") || room["lastUpdateTime"].as_i64()? < start {
            return None;
        }
        let next = &room["next"];
        Some(Self {
            point: next["processPoint"].as_f64()?,
            max: next["maxPoint"].as_i64().filter(|&max| max > 0)?,
        })
    }

    pub(super) fn read_order(room: &Value, start: i64) -> Option<(i64, Self)> {
        let id = room["next"]["order"].as_i64().filter(|&id| id >= 0)?;
        Some((id, Self::read(room, start)?))
    }

    pub(super) fn current_order(state: &mut PlayerState, slot: &str, start: i64) -> Option<(i64, Self)> {
        let room = state.get(&["building", "rooms", "TRADING", slot])?;
        let (id, work) = Self::read_order(&room, start)?;
        (work.point > 0.0 && work.point <= work.max as f64 && trading_order_ids(state, slot).0 == id)
            .then_some((id, work))
    }

    pub(super) fn partial(&self) -> bool {
        self.point > 0.0 && self.point < self.max as f64
    }

    pub(super) fn standard_partial(&self) -> bool {
        self.point > 1.0e-6 && self.point < self.max as f64
            && ORDER_SECONDS.iter().any(|&(_, normal)| normal == self.max)
    }
}

pub(super) fn blocking_opening_order(state: &mut PlayerState, slot: &str, start: i64) -> Option<GoldOpeningWork> {
    let (id, work) = GoldOpeningWork::current_order(state, slot, start)?;
    (id < i64::MAX && fixed_order(state, slot, id)?["type"].as_str() == Some("O_GOLD"))
        .then_some(work)
}

/// 同时刻换班且期间不加速、交付或切换策略时，旧班组无法另锁一单。
pub fn has_blocking_opening_lock(state: &mut PlayerState, slot: &str, start: i64) -> bool {
    crate::accrue::building_clock(state).is_some_and(|clock| clock >= start)
        && blocking_opening_order(state, slot, start).is_some()
}

pub fn prepare_fixed_orders(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if !fixed_orders_enabled(state) {
        return Ok(());
    }
    let Some(constants) = ProductionTables::load(package).trading else { return Ok(()); };
    let uid = state.get_i64_or_zero(&status_path("uid"));
    let slots = state.object_keys(&["building", "rooms", "TRADING"]).unwrap_or_default();
    let initialize = now > 0 && TRADE_INIT.enabled(state);
    let mut started = Vec::new();
    let staffing = PRODUCTION_IDLE.enabled(state);
    for slot in slots {
        let switched = staffing && refresh_staffing(state, &slot, now)?;
        if switched {
            started.push(slot.clone());
        }
        if state.get_i64(&tr_path(&slot, "state")) != Some(1) {
            continue;
        }
        let level = state
            .get_i64(&["building", "roomSlots", &slot, "level"])
            .unwrap_or(1);
        if initialize
            && state.get_str(&["building", "roomSlots", &slot, "roomId"]).as_deref()
                == Some("TRADING")
            && state.get_i64(&["building", "roomSlots", &slot, "state"]) == Some(2)
            && !state.contains(&tr_path(&slot, "next"))
            && !state.contains(&tr_path(&slot, "stock"))
        {
            let strategy = tr_path(&slot, "strategy");
            if state.get_str(&strategy).is_none() {
                state.set_value(&strategy, json!("O_GOLD"))?;
            }
            let limit = tr_path(&slot, "stockLimit");
            if state.get_i64(&limit).is_none() {
                state.set_i64(&limit, constants.order_limit(level))?;
            }
            state.set_value(&tr_path(&slot, "stock"), Value::Array(Vec::new()))?;
            state.set_i64(&tr_path(&slot, "lastUpdateTime"), now)?;
            state.set_i64(&tr_next_path(&slot, "maxPoint"), DEFAULT_ORDER_SECONDS)?;
            state.set_i64(&tr_next_path(&slot, "processPoint"), DEFAULT_ORDER_SECONDS)?;
            if !switched {
                started.push(slot.clone());
            }
        }
        let Some(work) = TradeWork::read(state, &constants, &slot) else { continue };
        if !TradeWork::has_stock_array(state, &slot) {
            continue;
        }
        let (pending, _) = trading_order_ids(state, &slot);
        let mut plan = fixed_order(state, &slot, pending);
        if plan.is_none() && work.remaining() == work.max_point as f64 && !work.full() {
            let mut points = work.max_point;
            let traits = trade_order_traits(state, Some(package), &slot);
            let strategy = state.get_str(&tr_path(&slot, "strategy"));
            let Some(order) = generate_order(
                uid, pending, level, strategy.as_deref().unwrap_or("O_GOLD"), traits, &constants, &mut points, true,
            ) else { continue };
            state.set_i64(&tr_next_path(&slot, "order"), pending)?;
            state.set_i64(&tr_next_path(&slot, "processPoint"), points)?;
            state.set_i64(&tr_next_path(&slot, "maxPoint"), points)?;
            crate::ext::ext_set(state, &pending_path(&slot), order.clone())?;
            plan = Some(order);
        }
        state.set_f64(&tr_next_path(&slot, "speed"), order_rate(plan.as_ref(), work.bonus))?;
    }
    if !started.is_empty() {
        refresh_trading_timeline(state, &constants, &started, now)?;
    }
    Ok(())
}
