use super::*;

impl Model<'_> {
    pub(super) fn gold_orders(&self, state: &mut PlayerState) -> Vec<GoldOrder<'_>> {
        let mut result = Vec::new();
        for r in self.rooms.iter().filter(|r| r.kind == "TRADING") {
            let Some(Value::Array(stock)) =
                state.get(&["building", "rooms", "TRADING", &r.id, "stock"])
            else {
                continue;
            };
            result.extend(stock.iter().filter_map(|order| gold_order(&r.id, order)));
        }
        result
    }

    pub(super) fn deliver(&self, state: &mut PlayerState, end: i64) -> Result<Vec<Value>> {
        let available = state
            .inventory_count(GOLD_BAR)
            .saturating_sub(self.delivery_floor);
        let orders = self.gold_orders(state);
        let mut deliveries = Vec::new();
        for choice in best_deliveries(&orders, available) {
            let order = &orders[choice];
            let Some(receipt) = self.deliver_order(state, end, order.slot, order.id)? else {
                continue;
            };
            let bars: i64 = receipt
                .delivery
                .iter()
                .filter(|cost| cost.id == GOLD_BAR)
                .map(|cost| cost.count)
                .sum();
            let lmd = receipt
                .gain
                .filter(|gain| gain.id == LMD && gain.item_type == "GOLD")
                .map_or(0, |gain| gain.count);
            deliveries.push(json!({
                "slotId": order.slot, "orderId": receipt.inst_id, "goldBars": bars, "lmd": lmd
            }));
        }
        Ok(deliveries)
    }
}

pub(super) struct GoldOrder<'a> {
    pub(super) slot: &'a str,
    pub(super) id: i64,
    pub(super) cost: i64,
    pub(super) lmd: i64,
}

pub(super) fn gold_order<'a>(slot: &'a str, order: &Value) -> Option<GoldOrder<'a>> {
    let id = order["instId"].as_i64()?;
    if order["gain"]["id"].as_str() != Some(LMD) || order["gain"]["type"].as_str() != Some("GOLD") {
        return None;
    }
    let lmd = order["gain"]["count"].as_i64().filter(|&n| n > 0)?;
    let mut cost = 0i64;
    for item in order["delivery"].as_array().into_iter().flatten() {
        if item["id"].as_str() != Some(GOLD_BAR)
            || !matches!(item["type"].as_str(), None | Some("MATERIAL"))
        {
            return None;
        }
        cost = cost.saturating_add(item["count"].as_i64().unwrap_or(1).max(0));
    }
    Some(GoldOrder {
        slot,
        id,
        cost,
        lmd,
    })
}

/// 当前可交订单的 0/1 背包；同值少用赤金，保留原有交单顺序。
fn best_deliveries(orders: &[GoldOrder<'_>], available: i64) -> Vec<usize> {
    let total = orders.iter().fold(0i64, |n, o| n.saturating_add(o.cost));
    if total <= available {
        return (0..orders.len()).collect();
    }
    const MAX_KNAPSACK_BARS: i64 = 4096;
    let limit = available.clamp(0, MAX_KNAPSACK_BARS);
    let mut states = BTreeMap::from([(0i64, (0i64, Vec::<usize>::new()))]);
    let mut updates = Vec::new();
    for (i, order) in orders.iter().enumerate() {
        if order.cost > limit {
            continue;
        }
        for (&cost, (lmd, chosen)) in states.range(..=limit - order.cost) {
            let next = cost + order.cost;
            let gain = lmd.saturating_add(order.lmd);
            if states.get(&next).is_none_or(|old| gain > old.0) {
                let mut selection = Vec::with_capacity(chosen.len() + 1);
                selection.extend_from_slice(chosen);
                selection.push(i);
                updates.push((next, (gain, selection)));
            }
        }
        states.extend(updates.drain(..));
    }
    states
        .into_iter()
        .max_by_key(|(cost, (lmd, _))| (*lmd, std::cmp::Reverse(*cost)))
        .map(|(_, (_, chosen))| chosen)
        .unwrap_or_default()
}
