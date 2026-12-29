use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveredOrder {
    pub inst_id: Option<i64>,
    pub delivery: Vec<RewardBundle>,
    pub gain: RewardBundle,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeliveryOutcome {
    pub rooms: BTreeMap<String, Vec<DeliveredOrder>>,
}

impl DeliveryOutcome {
    pub fn count(&self) -> usize {
        self.rooms.values().map(Vec::len).sum()
    }

    fn record(&self, state: &mut PlayerState, package: Option<&Package>, now: i64) -> RuleResult {
        let mut by_item = BTreeMap::new();
        let mut report_totals = BTreeMap::<&str, (i64, i64)>::new();
        for order in self.rooms.values().flatten() {
            // 零交付的特殊订单也推进“任意订单”；指定货物任务按原生订单首项。
            let item = order.delivery.first().map_or("", |cost| cost.id.as_str());
            *by_item.entry(item).or_insert(0i64) += 1;
            let gain = &order.gain;
            if matches!(gain.item_type.as_str(), "GOLD" | "DIAMOND_SHD") {
                let (count, orders) = report_totals.entry(&gain.id).or_default();
                *count = count.saturating_add(gain.count);
                *orders = orders.saturating_add(1);
            }
        }
        if let Some(package) = package {
            crate::backflow::advance(state, package, now, crate::backflow::Progress::Trade, self.count() as i64)?;
            for (item, count) in by_item {
                crate::mission::on_delivery_order(state, package, now, item, count)?;
            }
        }
        crate::report::assist_report_add_trading(state, now, report_totals)
    }
}

#[derive(Clone, Copy)]
enum DeliveryMode {
    Batch,
    Single(Option<i64>),
}

fn order_resource(bundle: &RewardBundle) -> crate::item::Resource<'_> {
    match bundle.item_type.as_str() {
        "GOLD" | "DIAMOND_SHD" => crate::item::Resource::of(&bundle.item_type, &bundle.id, None),
        _ => crate::item::Resource::Inventory(&bundle.id),
    }
}

fn order_costs(order: &Value) -> Option<Vec<RewardBundle>> {
    order
        .get("delivery")?
        .as_array()?
        .iter()
        .map(|item| {
            Some(RewardBundle::new(
                item.get("id")?.as_str()?,
                item.get("count")?.as_i64()?,
                item.field_str("type").unwrap_or("MATERIAL"),
            ))
            .filter(|cost| !cost.id.is_empty() && cost.count >= 0)
        })
        .collect()
}

fn settle_one(
    state: &mut PlayerState,
    order: &Value,
    event: Option<(&Package, i64)>,
) -> RuleResult<Option<DeliveredOrder>> {
    let delivery = order_costs(order).or_internal("贸易订单缺少有效交付清单")?;
    let gain = order.get("gain").or_internal("贸易订单缺少报酬")?;
    let gain = RewardBundle::new(
        gain.field_str("id").filter(|id| !id.is_empty()).or_internal("贸易订单缺少报酬物品")?,
        gain.field_i64("count").filter(|&count| count > 0).or_internal("贸易订单报酬数量无效")?,
        gain.field_str("type").filter(|ty| !ty.is_empty()).or_internal("贸易订单缺少报酬类型")?,
    );
    let costs = delivery.iter().map(|cost| (order_resource(cost), cost.count));
    let totals = crate::item::Resource::totals(costs).or_internal("贸易订单交付总量溢出")?;
    if totals.iter().any(|(resource, count)| resource.balance(state) < *count) {
        return Ok(None);
    }
    for (resource, count) in totals {
        resource.debit(state, event, "订单材料", count)?;
    }
    order_resource(&gain).credit(state, gain.count)?;
    Ok(Some(DeliveredOrder {
        inst_id: order.field_i64("instId"),
        delivery,
        gain,
    }))
}

pub fn delivery_order(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    slot_id: &str,
    order_id: Option<i64>,
) -> RuleResult<DeliveryOutcome> {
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
) -> RuleResult<DeliveryOutcome> {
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
) -> RuleResult<DeliveryOutcome> {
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
                    .position(|order| order.field_i64("instId") == Some(id))
                else {
                    continue;
                };
                Some(index)
            }
            DeliveryMode::Single(None) => Some(0),
            DeliveryMode::Batch => None,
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
            state.set_value(&tr_path(slot, "stock"), Value::Array(remaining))?;
        }
    }
    outcome.record(state, package, now)?;
    Ok(outcome)
}
