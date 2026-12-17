//! 贸易站交付结算与加速任务进度。

use std::collections::BTreeMap;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;
use crate::RuleError;

pub use dtnext_rules_base::trading::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveredOrder {
    pub inst_id: Option<i64>,
    pub delivery: Vec<Bundle>,
    pub gain: Option<Bundle>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeliveryOutcome {
    pub rooms: BTreeMap<String, Vec<DeliveredOrder>>,
}

impl DeliveryOutcome {
    pub fn count(&self) -> usize {
        self.rooms.values().map(Vec::len).sum()
    }

    fn record(
        &self,
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
    ) -> Result<(), RuleError> {
        let mut by_item = BTreeMap::new();
        let mut report_totals = BTreeMap::<&str, (i64, i64)>::new();
        for order in self.rooms.values().flatten() {
            // 零交付的特殊订单也推进“任意订单”；指定货物任务按原生订单首项。
            let item = order.delivery.first().map_or("", |cost| cost.id.as_str());
            *by_item.entry(item).or_insert(0i64) += 1;
            if let Some(gain) = &order.gain {
                // 与实际货币入账采用同一物品类型；合成玉没有第二次折算。
                if matches!(gain.ty.as_str(), "GOLD" | "DIAMOND_SHD") && !gain.id.is_empty() {
                    let (count, orders) = report_totals.entry(&gain.id).or_default();
                    *count = count.saturating_add(gain.count.max(0));
                    *orders = orders.saturating_add(1);
                }
            }
        }
        if let Some(package) = package {
            // 单笔、批量与整站结算共用成功交付凭据，回归订单任务与周期任务按同一批入账。
            crate::backflow::advance(state, package, now, crate::backflow::Progress::Trade, self.count() as i64)?;
            for (item, count) in by_item {
                crate::mission_on_delivery_order(state, package, now, item, count)?;
            }
        }
        let report_totals: Vec<_> = report_totals.into_iter()
            .map(|(item_id, (count, orders))| (item_id, count, orders)).collect();
        crate::building_report::assist_report_add_trading(state, now, &report_totals);
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum DeliveryMode {
    Sale,
    Batch,
    Single(Option<i64>),
}

fn order_resource(bundle: &Bundle) -> crate::item::Resource<'_> {
    match bundle.ty.as_str() {
        "GOLD" | "DIAMOND_SHD" => crate::item::Resource::of(&bundle.ty, &bundle.id, None),
        _ => crate::item::Resource::Inventory(&bundle.id),
    }
}

fn order_costs(order: &Value) -> Option<Vec<Bundle>> {
    order
        .get("delivery")?
        .as_array()?
        .iter()
        .map(|item| {
            Some(Bundle {
                id: item.get("id")?.as_str()?.to_owned(),
                ty: item
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("MATERIAL")
                    .to_owned(),
                count: item.get("count")?.as_i64()?,
            })
            .filter(|cost| !cost.id.is_empty() && cost.count >= 0)
        })
        .collect()
}

fn settle_one(
    state: &mut PlayerState,
    order: &Value,
    event: Option<(&Package, i64)>,
) -> Result<Option<DeliveredOrder>, RuleError> {
    let Some(delivery) = order_costs(order) else {
        return Ok(None);
    };
    let costs = delivery.iter().map(|cost| (order_resource(cost), cost.count));
    let Some(totals) = crate::item::Resource::totals(costs) else {
        return Ok(None);
    };
    if totals.iter().any(|(resource, count)| resource.balance(state) < *count) {
        return Ok(None);
    }
    for (resource, count) in totals {
        resource.debit(state, event, "订单材料", count)?;
    }
    let gain = order.get("gain").and_then(|gain| {
        let id = gain.get("id")?.as_str()?.to_owned();
        (!id.is_empty()).then(|| Bundle {
            id,
            ty: gain
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("MATERIAL")
                .to_owned(),
            count: gain.get("count").and_then(Value::as_i64).unwrap_or(0),
        })
    });
    if let Some(bundle) = &gain {
        order_resource(bundle).credit(state, bundle.count)?;
    }
    Ok(Some(DeliveredOrder {
        inst_id: order.get("instId").and_then(Value::as_i64),
        delivery,
        gain,
    }))
}

pub fn settle_sale(
    state: &mut PlayerState,
    package: Option<&Package>,
    _constants: &TradingConstants,
    slot_ids: &[String],
    now: i64,
) -> Result<DeliveryOutcome, RuleError> {
    deliver(
        state,
        package,
        now,
        slot_ids.iter().map(String::as_str),
        DeliveryMode::Sale,
    )
}

pub fn delivery_order(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    slot_id: &str,
    order_id: Option<i64>,
) -> Result<DeliveryOutcome, RuleError> {
    deliver(
        state,
        package,
        now,
        std::iter::once(slot_id),
        DeliveryMode::Single(order_id),
    )
}

pub fn delivery_batch(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    slot_ids: &[String],
) -> Result<DeliveryOutcome, RuleError> {
    deliver(
        state,
        package,
        now,
        slot_ids.iter().map(String::as_str),
        DeliveryMode::Batch,
    )
}

fn deliver<'a>(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    slots: impl Iterator<Item = &'a str>,
    mode: DeliveryMode,
) -> Result<DeliveryOutcome, RuleError> {
    let mut outcome = DeliveryOutcome::default();
    for slot in slots {
        if outcome.rooms.contains_key(slot) {
            continue;
        }
        // 批量协议保留每个请求房间，未知或无可交订单时回空列表。
        let receipts = outcome.rooms.entry(slot.to_owned()).or_default();
        let Some(Value::Array(stock)) = state.get(&tr_path(slot, "stock")) else {
            continue;
        };
        let selected = match mode {
            DeliveryMode::Single(Some(id)) => {
                let Some(index) = stock
                    .iter()
                    .position(|order| order.get("instId").and_then(Value::as_i64) == Some(id))
                else {
                    continue;
                };
                Some(index)
            }
            DeliveryMode::Single(None) => Some(0),
            DeliveryMode::Sale | DeliveryMode::Batch => None,
        };
        let mut remaining = Vec::new();
        for (index, order) in stock.into_iter().enumerate() {
            if selected.is_none_or(|want| index == want) {
                if let Some(receipt) = settle_one(state, &order, package.map(|pkg| (pkg, now)))? {
                    receipts.push(receipt);
                    continue;
                }
            }
            remaining.push(order);
        }
        if !receipts.is_empty() {
            if matches!(mode, DeliveryMode::Sale) {
                state.set_i64(&tr_path(slot, "lastUpdateTime"), now)?;
            }
            state.set_value(&tr_path(slot, "stock"), Value::Array(remaining))?;
        }
    }
    outcome.record(state, package, now)?;
    Ok(outcome)
}

/// 加速 next.order 所指的生产订单；调用方先按 now 推进自然生产。
/// 无人机最多扣到完成当前订单所需的数量，产成品留在 stock 等待正常交付。
pub fn accelerate_order(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_id: &str,
    order_id: i64,
    cost: Option<i64>,
    now: i64,
    package: Option<&dtnext_data::Package>,
) -> Result<AccelerateOutcome, RuleError> {
    let outcome = accelerate_production(state, constants, slot_id, order_id, cost, now, package)?;
    if let (true, Some(package)) = (outcome.applied, package) {
        crate::mission::on_accelerate_order(state, package)?;
    }
    Ok(outcome)
}
