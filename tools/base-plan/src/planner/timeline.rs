//! 仅采样最终方案的复演副本。每个时点从该班开头独立推进，不拆分真实结算。
use super::*;

type Alerts = BTreeSet<(&'static str, String)>;

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Timeline {
    points: Vec<Value>,
    alerts: Vec<Value>,
    drone_choices: Vec<Value>,
    incomplete: bool,
    #[serde(skip)]
    active: Alerts,
    #[serde(skip)]
    probes: usize,
    #[serde(skip)]
    last_used: i64,
}

impl Model<'_> {
    fn stocks(&self, state: &mut PlayerState, at: i64, phase: &str) -> (Value, Alerts) {
        let mut warnings = BTreeSet::new();
        let bars = state.inventory_count(GOLD_BAR).max(0);
        let needed = self
            .gold_orders(state)
            .into_iter()
            .fold(0_i64, |n, row| n.saturating_add(row.cost));
        if needed > bars.saturating_sub(self.reserve).max(0) {
            warnings.insert(("gold", String::new()));
        }
        let drones = drone_balance(state);
        let cap = state
            .get_i64(&["building", "status", "labor", "maxValue"])
            .filter(|v| *v > 0);
        if cap.is_some_and(|n| drones >= n) {
            warnings.insert(("drones", String::new()));
        }
        let mut orders: i64 = 0;
        let mut order_cap = Some(0_i64);
        let mut batches: i64 = 0;
        let mut warehouse_cap = Some(0_i64);
        for room in &self.rooms {
            let slot = &room.id;
            if room.kind == "TRADING" {
                let ready = state
                    .array_len(&["building", "rooms", "TRADING", slot, "stock"])
                    .unwrap_or(0) as i64;
                let limit = state
                    .get_i64(&["building", "rooms", "TRADING", slot, "stockLimit"])
                    .filter(|n| *n > 0);
                orders = orders.saturating_add(ready);
                order_cap = order_cap.zip(limit).map(|(sum, n)| sum.saturating_add(n));
                if limit.is_some_and(|n| ready >= n) {
                    warnings.insert(("orders", slot.clone()));
                }
            } else if room.kind == "MANUFACTURE" {
                let stored = state
                    .get_i64(&[
                        "building",
                        "rooms",
                        "MANUFACTURE",
                        slot,
                        "outputSolutionCnt",
                    ])
                    .unwrap_or(0)
                    .max(0);
                let free = current_formula(state, slot)
                    .and_then(|id| self.formulas.get(&id))
                    .and_then(|f| rules::manufacture::warehouse_available(state, f, slot, at));
                batches = batches.saturating_add(stored);
                warehouse_cap = warehouse_cap
                    .zip(free)
                    .map(|(sum, n)| sum.saturating_add(stored).saturating_add(n));
                if free == Some(0) && stored > 0 {
                    warnings.insert(("warehouse", slot.clone()));
                }
            }
        }
        (
            json!({
                "at": at, "phase":phase, "gold":bars, "orderGold":needed,
                "orders":orders, "orderCap":order_cap, "warehouse":batches, "warehouseCap":warehouse_cap,
                "drones":drones, "droneCap":cap,
            }),
            warnings,
        )
    }
}

impl Timeline {
    fn sample(
        &mut self,
        model: &Model<'_>,
        opening: &PlayerState,
        at: i64,
    ) -> Option<(Value, Alerts)> {
        let mut state = opening.fork();
        if model.tick(&mut state, at).is_err() {
            self.incomplete = true;
            return None;
        }
        Some(model.stocks(&mut state, at, "sample"))
    }

    fn record(
        &mut self,
        model: &Model<'_>,
        point: (Value, Alerts),
        start: Option<&PlayerState>,
        visit: Option<i64>,
    ) {
        let (row, alerts) = point;
        let at = row["at"].as_i64().unwrap_or_default();
        let previous = self
            .points
            .last()
            .and_then(|v| v["at"].as_i64())
            .unwrap_or(at);
        let new = alerts.difference(&self.active).cloned().collect::<Vec<_>>();
        for (kind, slot) in new {
            // 在观察到的跃迁区间定位到分钟；达到总探测上限仍返回区间，不编造精确时刻。
            let (mut lo, mut hi) = (previous, at);
            if let Some(opening) = start {
                while hi - lo > 60 && self.probes < 96 {
                    self.probes += 1;
                    let mid = lo + (hi - lo) / 2;
                    let Some((_, active)) = self.sample(model, opening, mid) else {
                        break;
                    };
                    if active.contains(&(kind, slot.clone())) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
            }
            self.alerts
                .push(json!({"kind":kind, "slot":slot, "from":lo, "by":hi, "visit":visit}));
        }
        self.active = alerts;
        self.points.push(row);
    }

    pub(super) fn before_settlement(
        &mut self,
        model: &Model<'_>,
        mut opening: PlayerState,
        ending: &mut PlayerState,
        shift: Shift,
    ) {
        let arrival = shift.visit_at_end.then_some(shift.end);
        self.record(
            model,
            model.stocks(&mut opening, shift.start, "start"),
            None,
            arrival,
        );
        let stride = (model.options.hours * 3600 / 96).max(15 * 60);
        let mut at = shift.start.saturating_add(stride);
        while at < shift.end {
            if let Some(point) = self.sample(model, &opening, at) {
                self.record(model, point, Some(&opening), arrival);
            }
            at = at.saturating_add(stride);
        }
        self.record(
            model,
            model.stocks(ending, shift.end, "before"),
            Some(&opening),
            arrival,
        );
        if self.last_used <= 0 || !shift.visit_at_start || !shift.visit_at_end {
            return;
        }
        // 只比较库存：同一阵容和生产安排，把上次花的无人机留到这次，恢复仍走原规则。
        let kept = drone_balance(&mut opening).saturating_add(self.last_used);
        if opening
            .set_i64(&["building", "status", "labor", "value"], kept)
            .is_err()
            || model.tick(&mut opening, shift.end).is_err()
        {
            self.incomplete = true;
            return;
        }
        self.drone_choices.push(json!({
            "at":shift.start, "used":self.last_used, "next":shift.end,
            "spendNow":drone_balance(ending), "hold":drone_balance(&mut opening)
        }));
    }

    pub(super) fn after_settlement(
        &mut self,
        model: &Model<'_>,
        state: &mut PlayerState,
        shift: Shift,
        used: i64,
    ) {
        self.last_used = used;
        if shift.visit_at_end {
            self.record(model, model.stocks(state, shift.end, "after"), None, None);
        }
    }
}
