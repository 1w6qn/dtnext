use dtnext_rules_core::item::consumable;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reset;

use super::{cost::Cost, Draw, DrawPool};
use crate::{ext_get_i64, ext_set_i64, gacha_type, is_consumable_type, GachaTables, Resource};

const INSUFFICIENT: &str = "资源不足，无法抽卡";

fn free_path(pool_id: &str) -> [&str; 4] {
    ["gacha", "limit", pool_id, "leastFree"]
}

impl GachaTables {
    pub(super) fn refresh_free_draws(&self, state: &mut PlayerState, now: i64) -> RuleResult<bool> {
        let mut changed = false;
        for (pool_id, free) in &self.free {
            if free.available(now) {
                changed |= self.refresh_limit_free(state, pool_id, now)?;
            } else if now > free.end_time && state.get_i64_or_zero(&free_path(pool_id)) > 0 {
                changed |= state.set_i64(&free_path(pool_id), 0)?;
            }
        }
        Ok(changed)
    }

    // 登录与实际寻访共用同一游戏日标记，已用完的次数不能在当天重发。
    pub(super) fn refresh_limit_free(
        &self,
        state: &mut PlayerState,
        pool_id: &str,
        now: i64,
    ) -> RuleResult<bool> {
        let Some(free) = self.free.get(pool_id).filter(|entry| entry.available(now)) else {
            return Ok(false);
        };
        let path = ["gacha", "limit", pool_id, "freeDay"];
        let day = reset::game_day_key(now);
        let issued = ext_get_i64(state, &path);
        if issued.is_some_and(|last| last >= day) {
            return Ok(false);
        }
        let balance = free_path(pool_id);
        // 官服存档只有当日剩余次数，零也表示本日已经发过。
        if issued.is_none() && state.get_i64(&balance).is_some() {
            if let Some(imported) = reset::imported_day(state).filter(|&last| last >= day) {
                return ext_set_i64(state, &path, imported);
            }
        }
        ext_set_i64(state, &path, day)?;
        state.set_i64(&balance, free.count)?;
        Ok(true)
    }
}

impl DrawPool<'_> {
    pub(super) fn pay(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        use_tkt: i64,
        draw: Draw<'_>,
    ) -> RuleResult {
        let costs = self.quote(package, now, use_tkt, draw)?;
        state.try_update(|next| {
            for cost in costs {
                self.pay_cost(next, package, now, use_tkt, cost)?;
            }
            Ok(())
        })
    }

    fn pay_cost(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        use_tkt: i64,
        cost: Cost<'_>,
    ) -> RuleResult {
        if cost.ty == "LIMITED_FREE_GACHA" {
            let path = free_path(&self.pool.pool_id);
            let available = state.get_i64_or_zero(&path);
            RuleError::reject_if(available < cost.count, INSUFFICIENT)?;
            state.set_i64(&path, available - cost.count)?;
            return Ok(());
        }

        if use_tkt == gacha_type::TEN_TICKET {
            // 自动十连按表顺序查本池限定券，未持有时才扣普通十连券。
            for item in self.tables.limited_ten_tickets(self.pool, now) {
                if let Some(payment) = consumable::payment(state, now, item, None, cost.count)? {
                    return payment.apply(state);
                }
            }
        } else if is_consumable_type(cost.ty) {
            return consumable::payment(state, now, cost.id, None, cost.count)?
                .or_bad_request(INSUFFICIENT)?
                .apply(state);
        }
        let resource = Resource::of(cost.ty, cost.id, None);
        RuleError::reject_if(resource.balance(state) < cost.count, INSUFFICIENT)?;
        resource.debit(state, Some((package, now)), cost.id, cost.count)
    }
}
