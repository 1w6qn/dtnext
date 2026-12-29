use dtnext_rules_core::prelude::*;

use crate::room::speed::RoomSpeed;

impl RoomSpeed {
    pub(super) fn write(
        &self,
        state: &mut PlayerState,
        room: &str,
        slot: &str,
        field: &str,
    ) -> RuleResult<usize> {
        let path = ["building", "rooms", room, slot, "buff", field];
        let mut written = 0;
        if state
            .get_f64(&path)
            .is_none_or(|current| (current - self.speed).abs() > 1e-9)
        {
            state.set_value(&path, Value::from(self.speed))?;
            written += 1;
        }
        written += match room {
            "TRADING" => self.write_trading(state, slot)?,
            "MANUFACTURE" => self.write_manufacture(state, slot)?,
            _ => 0,
        };
        Ok(written)
    }

    fn write_trading(&self, state: &mut PlayerState, slot: &str) -> RuleResult<usize> {
        let mut written = 0;
        if let Some(limit) = self.trade_limit {
            let path = ["building", "rooms", "TRADING", slot, "buff", "limit"];
            if state.get_i64(&path) != Some(limit) {
                state.set_i64(&path, limit)?;
                written += 1;
            }
        }
        if let Some(stock_limit) = self.trade_stock_limit {
            let path = ["building", "rooms", "TRADING", slot, "stockLimit"];
            if state.get_i64(&path) != Some(stock_limit) {
                state.set_i64(&path, stock_limit)?;
                written += 1;
            }
        }
        Ok(written)
    }

    fn write_manufacture(&self, state: &mut PlayerState, slot: &str) -> RuleResult<usize> {
        let mut written = 0;
        let capacity = ["building", "rooms", "MANUFACTURE", slot, "buff", "capacity"];
        if state.get_i64(&capacity).unwrap_or(0) != self.capacity {
            state.set_i64(&capacity, self.capacity)?;
            written += 1;
        }
        let speed = ["building", "rooms", "MANUFACTURE", slot, "buff", "sSpeed"];
        if state
            .get(&speed)
            .and_then(|value| value.as_f64())
            .is_some_and(|current| (current - self.s_speed).abs() > 1e-9)
        {
            state.set_value(&speed, Value::from(self.s_speed))?;
            written += 1;
        }
        let flag = [
            "building",
            "rooms",
            "MANUFACTURE",
            slot,
            "buff",
            "flag",
            "ignoreGlobalSpeed",
        ];
        let ignore = state
            .get(&flag)
            .and_then(|value| value.as_i64())
            .unwrap_or(0);
        // 撤销归零技能时只清已有标记，保留官方省略的键。
        if self.zeroing != (ignore == 1) {
            state.set_value(&flag, Value::from(i64::from(self.zeroing)))?;
            written += 1;
        }
        Ok(written)
    }
}
