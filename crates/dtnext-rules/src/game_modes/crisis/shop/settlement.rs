use std::collections::BTreeMap;

use dtnext_rules_core::prelude::*;

use super::catalog::{Good, Shelf};
use super::contracts::Progress;
use super::{refresh_contracts, ShopVersion};

pub(super) struct Ledger {
    version: ShopVersion,
    rows: Value,
    counts: BTreeMap<String, i64>,
}

impl Ledger {
    pub(super) fn load(state: &mut PlayerState, version: ShopVersion) -> Self {
        let rows = state
            .get(&version.ledger_path())
            .unwrap_or_else(|| json!([]));
        let mut counts = BTreeMap::<String, i64>::new();
        for row in rows.array_items() {
            let Some(id) = row.field_str("id") else {
                continue;
            };
            let count = row["count"].i64_or_zero();
            counts
                .entry(id.to_owned())
                .and_modify(|n| *n = (*n).max(count))
                .or_insert(count);
        }
        Self {
            version,
            rows,
            counts,
        }
    }

    fn count(&self, id: &str) -> i64 {
        self.counts.get(id).copied().unwrap_or_default()
    }

    fn purchased(&self, id: &str, shared: Option<&Self>) -> i64 {
        let own = self.count(id);
        shared.map_or(own, |other| own.max(other.count(id)))
    }

    // 列表只扣另一版多买的部分，避免两版同步后重复扣减。
    pub(super) fn additional_purchases(&self, other: &Self, id: &str) -> i64 {
        self.purchased(id, Some(other)) - self.count(id)
    }

    fn record(mut self, state: &mut PlayerState, id: &str, total: i64) -> RuleResult {
        let rows = self
            .rows
            .as_array_mut()
            .or_internal("危机合约商店库存记录无效")?;
        if let Some(row) = rows.iter_mut().find(|row| row["id"] == id) {
            row["count"] = json!(total);
        } else {
            rows.push(json!({"id": id, "count": total}));
        }
        state.set_value(&self.version.ledger_path(), self.rows)?;
        Ok(())
    }
}

enum StockUpdate {
    Normal {
        current: Ledger,
        shared: Option<Ledger>,
        total: Option<i64>,
    },
    Progress(Progress),
}

pub(super) struct Exchange<'a> {
    version: ShopVersion,
    good_id: &'a str,
    remaining: i64,
    reward: RewardBundle,
    stock: StockUpdate,
}

impl Good {
    pub(super) fn quote(
        &self,
        state: &mut PlayerState,
        version: ShopVersion,
        now: i64,
        count: i64,
    ) -> RuleResult<Exchange<'_>> {
        let (price, mut reward, stock) = match &self.shelf {
            Shelf::Permanent {
                contract: Some(contract),
                ..
            } => {
                let order = contract.order(state);
                let prices = version.tier_prices();
                RuleError::reject_if(
                    count != 1 || order > prices.len() as i64,
                    "阶梯商品已兑完或数量错误",
                )?;
                let (id, kind) = contract.reward(order);
                (
                    prices[(order - 1) as usize],
                    RewardBundle::new(id, 1, kind),
                    StockUpdate::Progress(Progress::from_order(order + 1)),
                )
            }
            _ => {
                let stock = self.reserve_stock(state, version, now, count)?;
                (self.price, self.item.clone(), stock)
            }
        };
        let cost = price.checked_mul(count).or_bad_request("兑换金额溢出")?;
        let balance = state.get_i64_or_zero(&version.balance_path());
        RuleError::reject_if(cost > balance, "合约赏金不足")?;
        reward.count = reward
            .count
            .checked_mul(count)
            .filter(|n| *n <= i64::from(i32::MAX))
            .or_bad_request("兑换数量溢出")?;
        Ok(Exchange {
            version,
            good_id: &self.id,
            remaining: balance - cost,
            reward,
            stock,
        })
    }

    fn reserve_stock(
        &self,
        state: &mut PlayerState,
        version: ShopVersion,
        now: i64,
        count: i64,
    ) -> RuleResult<StockUpdate> {
        let current = Ledger::load(state, version);
        let shared = self
            .shares_stock(now)
            .then(|| Ledger::load(state, version.other()));
        // 限购商品溢出按超限处理，不限购商品到记账时才报告累计溢出。
        let total = current
            .purchased(&self.id, shared.as_ref())
            .checked_add(count);
        RuleError::reject_if(
            self.limit >= 0 && total.is_none_or(|n| n > self.limit),
            "超过兑换上限",
        )?;
        RuleError::reject_if(
            self.item.item_type == "CHAR_SKIN"
                && state.get_i64_or_zero(&["skin", "characterSkins", &self.item.id]) > 0,
            "时装已经持有",
        )?;
        Ok(StockUpdate::Normal {
            current,
            shared,
            total,
        })
    }
}

impl Exchange<'_> {
    pub(super) fn settle(
        self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult<Vec<Value>> {
        let grant = crate::shop_buy::grant_single_shop_reward(
            state,
            Some(package),
            None,
            now,
            self.reward,
            false,
        )?;
        state.set_i64(&self.version.balance_path(), self.remaining)?;
        match self.stock {
            StockUpdate::Normal {
                current,
                shared,
                total,
            } => {
                let total = total.or_bad_request("累计数量溢出")?;
                current.record(state, self.good_id, total)?;
                if let Some(other) = shared {
                    other.record(state, self.good_id, total)?;
                }
            }
            StockUpdate::Progress(next) => {
                state.set_value(&self.version.progress_path(self.good_id), next.value())?;
                refresh_contracts(state, Some(package))?;
            }
        }
        Ok(if grant.reward_items.is_empty() {
            grant.items.iter().map(GrantedItem::to_json).collect()
        } else {
            grant.reward_items
        })
    }
}
