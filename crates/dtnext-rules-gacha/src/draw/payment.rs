use std::collections::HashSet;

use dtnext_rules_core::item::consumable::Instance;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reset;

use super::{cost::Cost, Draw, DrawPool};
use crate::{ext_get_i64, ext_set_i64, gacha_type, is_consumable_type, GachaTables, Resource};

const INSUFFICIENT: &str = "资源不足，无法抽卡";

fn free_path(pool_id: &str) -> [&str; 4] {
    ["gacha", "limit", pool_id, "leastFree"]
}

/// 限定池每日免费次数按国服游戏日刷新，窗口与实际抽取共用最后开放秒。
pub(super) fn refresh_limit_free(
    state: &mut PlayerState,
    tables: &GachaTables,
    pool_id: &str,
    now: i64,
) -> RuleResult {
    let free = some_or!(tables.free.get(pool_id), return Ok(()));
    let day = reset::game_day_key(now);
    if ext_get_i64(state, &["gacha", "limit", pool_id, "freeDay"]) == Some(day) {
        return Ok(());
    }
    let count = if free.available(now) { free.count } else { 0 };
    ext_set_i64(state, &["gacha", "limit", pool_id, "freeDay"], day)?;
    state.set_i64(&free_path(pool_id), count)?;
    Ok(())
}

enum Debit<'a> {
    Free {
        pool_id: &'a str,
        left: i64,
    },
    Ticket {
        item: &'a str,
        key: String,
        left: i64,
    },
    Resource(Resource<'a>, &'a str, i64),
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
        let mut plan = Vec::with_capacity(costs.len());
        for cost in costs {
            self.reserve(state, now, use_tkt, cost, &mut plan)?;
        }
        for debit in plan {
            debit.apply(state, package, now)?;
        }
        Ok(())
    }

    fn reserve<'a>(
        &'a self,
        state: &mut PlayerState,
        now: i64,
        use_tkt: i64,
        cost: Cost<'a>,
        plan: &mut Vec<Debit<'a>>,
    ) -> RuleResult {
        if cost.ty == "LIMITED_FREE_GACHA" {
            let pool_id = &self.pool.pool_id;
            let available = state.get_i64_or_zero(&free_path(pool_id));
            RuleError::reject_if(available < cost.count, INSUFFICIENT)?;
            plan.push(Debit::Free {
                pool_id,
                left: available - cost.count,
            });
            return Ok(());
        }

        let auto_ten = use_tkt == gacha_type::TEN_TICKET;
        let ticket = if auto_ten {
            self.first_limited_ticket(state, now)?
        } else if is_consumable_type(cost.ty) {
            Some((cost.id, valid_tickets(state, cost.id, now)?))
        } else {
            None
        };
        if let Some((item, instances)) = ticket {
            let mut remaining = cost.count;
            for instance in instances {
                let take = instance.count.min(remaining);
                plan.push(Debit::Ticket {
                    item,
                    key: instance.key,
                    left: instance.count - take,
                });
                remaining -= take;
                if remaining == 0 {
                    break;
                }
            }
            if remaining == 0 {
                return Ok(());
            }
            RuleError::reject_if(!auto_ten, INSUFFICIENT)?;
        }
        let resource = Resource::of(cost.ty, cost.id, None);
        RuleError::reject_if(resource.balance(state) < cost.count, INSUFFICIENT)?;
        plan.push(Debit::Resource(resource, cost.id, cost.count));
        Ok(())
    }

    // 自动十连按表顺序查本池限定券，未持有时才扣普通十连券。
    fn first_limited_ticket(
        &self,
        state: &mut PlayerState,
        now: i64,
    ) -> RuleResult<Option<(&str, Vec<Instance>)>> {
        for item in self.tables.limited_ten_tickets(self.pool, now) {
            let instances = valid_tickets(state, item, now)?;
            if !instances.is_empty() {
                return Ok(Some((item, instances)));
            }
        }
        Ok(None)
    }
}

fn valid_tickets(state: &mut PlayerState, item_id: &str, now: i64) -> RuleResult<Vec<Instance>> {
    let mut seen = HashSet::new();
    let mut instances = Vec::new();
    for key in state
        .object_keys(&["consumable", item_id])
        .unwrap_or_default()
    {
        let id = key
            .parse::<i32>()
            .map_err(|_| RuleError::bad_request("寻访券实例键不是有效 Int32"))?;
        RuleError::reject_if(!seen.insert(id), "寻访券实例编号重复")?;
        let count = state.get_i64_or_zero(&["consumable", item_id, &key, "count"]);
        let ts = state.get_i64_or_zero(&["consumable", item_id, &key, "ts"]);
        if count > 0 && (ts < 0 || ts > now) {
            instances.push(Instance { id, key, ts, count });
        }
    }
    // 客户端按 ts 升序使用有效实例，同期限按实例编号排序。
    instances.sort_unstable_by_key(|instance| (instance.ts, instance.id));
    Ok(instances)
}

impl Debit<'_> {
    fn apply(self, state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
        match self {
            Self::Free { pool_id, left } => {
                state.set_i64(&free_path(pool_id), left)?;
            }
            Self::Ticket { item, key, left } => {
                state.set_i64(&["consumable", item, &key, "count"], left)?;
            }
            Self::Resource(resource, id, count) => {
                resource.debit(state, Some((package, now)), id, count)?;
            }
        }
        Ok(())
    }
}
