use dtnext_rules_core::prelude::*;

use super::{Draw, DrawPool};
use crate::{
    gacha_type, PoolInfo, TicketSource, DIAMOND_SHARD_ID, ITEMS_CONTAINER, ITEM_TABLE, ITEM_TYPE_ENUM,
};

pub(super) struct Cost<'a> {
    pub(super) id: &'a str,
    pub(super) ty: &'a str,
    pub(super) count: i64,
    source: Option<TicketSource>,
}

impl<'a> Cost<'a> {
    fn ticket(ty: &'a str, count: i64) -> Self {
        Self {
            id: ty,
            ty,
            count,
            source: None,
        }
    }

    fn item(package: &'a Package, id: &'a str, count: i64) -> RuleResult<Self> {
        let ty = package
            .record(ITEM_TABLE, ITEMS_CONTAINER, id)
            .and_then(|record| record.enum_name("ItemType", ITEM_TYPE_ENUM))
            .ok_or_else(|| RuleError::bad_request(format!("物品不存在或不可用于抽卡：{id}")))?;
        Ok(Self {
            id,
            ty,
            count,
            source: TicketSource::for_kind(ty),
        })
    }
}

impl PoolInfo {
    fn unit_price(&self) -> RuleResult<i64> {
        self.price.or_internal("内容包缺少有效的寻访单价")
    }
}

impl DrawPool<'_> {
    pub(super) fn quote<'a>(
        &self,
        package: &'a Package,
        now: i64,
        use_tkt: i64,
        draw: Draw<'a>,
    ) -> RuleResult<Vec<Cost<'a>>> {
        let costs = self.costs(package, now, use_tkt, draw)?;
        let ten = matches!(draw, Draw::Ten(_));
        for cost in &costs {
            self.check_cost(cost, now, use_tkt, ten)?;
        }
        Ok(costs)
    }

    fn costs<'a>(
        &self,
        package: &'a Package,
        now: i64,
        use_tkt: i64,
        draw: Draw<'a>,
    ) -> RuleResult<Vec<Cost<'a>>> {
        use Draw::{Single, Ten};

        let cost = match (draw, use_tkt) {
            (_, gacha_type::DIAMOND) => Cost {
                id: DIAMOND_SHARD_ID,
                ty: "DIAMOND_SHD",
                source: None,
                count: self
                    .pool
                    .unit_price()?
                    .checked_mul(draw.count() as i64)
                    .or_internal("寻访费用溢出")?,
            },
            (Single(_), gacha_type::SINGLE_TICKET) => Cost::ticket("TKT_GACHA", 1),
            (Single(_), gacha_type::LIMIT_SINGLE) => Cost::ticket("LIMITED_FREE_GACHA", 1),
            (Single(_), gacha_type::CLASSIC_SINGLE) => Cost::ticket("CLASSIC_TKT_GACHA", 1),
            (Single(item_id), gacha_type::USE_ITEM) => {
                let id = item_id
                    .filter(|id| !id.is_empty())
                    .or_bad_request("使用道具抽卡时必须提供 itemId")?;
                Cost::item(package, id, 1)?
            }
            (Ten(_), gacha_type::TEN_TICKET) => Cost::ticket("TKT_GACHA_10", 1),
            (Ten(_), gacha_type::TEN_SINGLE_TKT) => Cost::ticket("TKT_GACHA", 10),
            (Ten(_), gacha_type::CLASSIC_TEN) => Cost::ticket("CLASSIC_TKT_GACHA_10", 1),
            (Ten(_), gacha_type::CLASSIC_TEN_SINGLE) => Cost::ticket("CLASSIC_TKT_GACHA", 10),
            (Ten(items), gacha_type::COMBINE_TEN | gacha_type::USE_ITEM) => {
                return self.combined_costs(package, now, items);
            }
            (_, other) => {
                let entry = match draw {
                    Single(_) => "单抽",
                    Ten(_) => "十连",
                };
                return Err(RuleError::bad_request(format!(
                    "不支持的抽卡类型：{other}（{entry}入口）"
                )));
            }
        };
        Ok(vec![cost])
    }

    fn combined_costs<'a>(
        &self,
        package: &'a Package,
        now: i64,
        items: &'a [(String, i64)],
    ) -> RuleResult<Vec<Cost<'a>>> {
        let merged = merge_items(items)?;
        let mut tickets = 0i64;
        let mut shards = 0i64;
        let mut costs = Vec::with_capacity(merged.len());
        for (id, count) in merged {
            let cost = Cost::item(package, id, count)?;
            match (cost.ty, cost.source) {
                ("DIAMOND_SHD", _) => shards = shards.saturating_add(count),
                ("TKT_GACHA" | "CLASSIC_TKT_GACHA", _)
                | (_, Some(TicketSource::Bound { ten: false, .. })) => {
                    tickets = tickets.saturating_add(count);
                }
                ("TKT_GACHA_10" | "CLASSIC_TKT_GACHA_10", _)
                | (_, Some(TicketSource::Bound { ten: true, .. } | TicketSource::LimitedTen)) => {
                    if matches!(cost.source, Some(TicketSource::LimitedTen)) {
                        self.tables.check_limited_ticket(self.pool, id, now)?;
                    }
                    tickets = tickets.saturating_add(count.saturating_mul(10));
                }
                _ => return Err(RuleError::bad_request(format!("物品不可用于抽卡：{id}"))),
            };
            costs.push(cost);
        }
        let missing = 10_i64.saturating_sub(tickets).max(0);
        let enough = if shards == 0 {
            missing == 0
        } else {
            let price = self.pool.unit_price()?;
            i128::from(shards) >= i128::from(missing) * i128::from(price)
        };
        RuleError::reject_if(!enough, "十连所付抽卡券不足 10 抽")?;
        Ok(costs)
    }

    fn check_cost(&self, cost: &Cost<'_>, now: i64, use_tkt: i64, ten: bool) -> RuleResult {
        let pool = self.pool;
        match (cost.ty, cost.source) {
            ("DIAMOND_SHD", _) if ten || use_tkt == gacha_type::DIAMOND => Ok(()),
            // 中坚池也可使用普通券，组合支付中的限定十连券已按卡池和时间校验。
            ("TKT_GACHA", _) => Ok(()),
            ("TKT_GACHA_10", _) | (_, Some(TicketSource::LimitedTen)) if ten => Ok(()),
            ("CLASSIC_TKT_GACHA", _) if pool.is_classic() => Ok(()),
            ("CLASSIC_TKT_GACHA_10", _) if ten && pool.is_classic() => Ok(()),
            ("LIMITED_FREE_GACHA", _) if !ten && pool.rule_type == "LIMITED" => {
                let available = self
                    .tables
                    .free
                    .get(&pool.pool_id)
                    .is_some_and(|entry| entry.available(now));
                RuleError::reject_if(!available, "当前卡池没有可用免费寻访")
            }
            (_, Some(TicketSource::Bound { .. })) => {
                let ticket = self
                    .tables
                    .bound_tickets
                    .get(cost.id)
                    .or_bad_request("定向寻访券缺少有效配置")?;
                RuleError::reject_if(
                    ticket.pool_id != pool.pool_id || now > ticket.end_time || (!ten && ticket.ten),
                    "寻访券与当前卡池、次数或时间不匹配",
                )
            }
            _ => Err(RuleError::bad_request("该物品或券种不可用于本次寻访")),
        }
    }
}

fn merge_items(items: &[(String, i64)]) -> RuleResult<Vec<(&str, i64)>> {
    RuleError::reject_if(items.is_empty(), "使用组合券或道具十连时必须提供 itemList")?;
    // 按首次出现顺序合并，避免同一物品分项校验通过后总余额不足。
    let mut merged: Vec<(&str, i64)> = Vec::with_capacity(items.len());
    for (id, count) in items {
        RuleError::reject_if(*count <= 0, "抽卡道具数量必须为正")?;
        if let Some((_, total)) = merged.iter_mut().find(|(key, _)| *key == id.as_str()) {
            *total = total.saturating_add(*count);
        } else {
            merged.push((id, *count));
        }
    }
    Ok(merged)
}
