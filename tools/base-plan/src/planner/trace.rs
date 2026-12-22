mod operations {
    //! 既有规则负责变更；和分片处理一样，在动作成功后刷新受影响的时间线。
    use super::*;

    impl Model<'_> {
        pub(super) fn refresh_factory(
            &self,
            state: &mut PlayerState,
            slots: &[String],
            now: i64,
        ) -> Result<()> {
            rules::recompute_char_scales_at(state, self.tick.package, now)?;
            for slot in slots {
                if let Some((next, _)) =
                    building::tick_manufacture(state, self.tick.formulas, slot, now)?
                {
                    state.set_i64(
                        &["building", "rooms", "MANUFACTURE", slot, "completeWorkTime"],
                        next,
                    )?;
                }
            }
            Ok(())
        }

        pub(super) fn collect(
            &self,
            state: &mut PlayerState,
            slots: &[String],
            supplement: i64,
            now: i64,
        ) -> Result<()> {
            rules::settle_manufacture(
                state,
                self.tick.package,
                self.tick.formulas,
                slots,
                supplement,
                self.input_capacity,
                now,
            )?;
            self.refresh_factory(state, slots, now)
        }

        pub(super) fn accelerate_factory(
            &self,
            state: &mut PlayerState,
            slot: &String,
            cost: Option<i64>,
            now: i64,
        ) -> Result<rules::AccelerateSolutionOutcome> {
            let result = rules::accelerate_solution(
                state,
                self.tick.formulas,
                slot,
                cost,
                self.manufact_drone_unit,
                now,
            )?;
            if result.applied {
                self.refresh_factory(state, std::slice::from_ref(slot), now)?;
            }
            Ok(result)
        }

        fn refresh_trade(&self, state: &mut PlayerState, slot: &str, now: i64) -> Result<()> {
            rules::recompute_char_scales_at(state, self.tick.package, now)?;
            rules::refresh_trading_timeline(state, self.trading, &[slot], now)?;
            Ok(())
        }

        pub(super) fn deliver_order(
            &self,
            state: &mut PlayerState,
            now: i64,
            slot: &str,
            id: i64,
        ) -> Result<Option<rules::trading::DeliveredOrder>> {
            let mut outcome = rules::delivery_order(state, self.tick.package, now, slot, Some(id))?;
            let receipt = outcome.rooms.get_mut(slot).and_then(Vec::pop);
            if receipt.is_some() {
                self.refresh_trade(state, slot, now)?;
            }
            Ok(receipt)
        }

        pub(super) fn accelerate_trade(
            &self,
            state: &mut PlayerState,
            slot: &str,
            id: i64,
            cost: i64,
            now: i64,
        ) -> Result<rules::AccelerateOutcome> {
            let result = rules::accelerate_order(
                state,
                self.trading,
                slot,
                id,
                Some(cost),
                now,
                self.tick.package,
            )?;
            if result.applied {
                self.refresh_trade(state, slot, now)?;
            }
            Ok(result)
        }
    }
}

mod replay {
    //! 从同一规划起点按输出动作重新执行，不复用候选、搜索、选单或无人机决策。
    use super::*;
    use anyhow::Context;

    #[derive(Deserialize)]
    #[serde(
        tag = "route",
        content = "body",
        rename_all_fields = "camelCase",
        deny_unknown_fields
    )]
    enum Operation {
        #[serde(rename = "/building/assignChar")]
        Assign {
            room_slot_id: String,
            char_inst_id_list: Vec<i64>,
        },
        #[serde(rename = "/building/changeManufactureSolution")]
        Manufacture {
            room_slot_id: String,
            target_formula_id: String,
            solution_count: i64,
        },
        #[serde(rename = "/building/changeStrategy")]
        Strategy { slot_id: String, strategy: String },
        #[serde(rename = "/building/settleManufacture")]
        Collect {
            room_slot_id_list: Vec<String>,
            supplement: i64,
        },
        #[serde(rename = "/building/deliveryOrder")]
        Deliver { slot_id: String, order_id: i64 },
        #[serde(rename = "/building/accelerateOrder")]
        TradeBoost {
            slot_id: String,
            order_id: i64,
            cost: i64,
        },
        #[serde(rename = "/building/accelerateSolution")]
        FactoryBoost { slot_id: String, cost: Option<i64> },
    }

    pub(super) fn start_actions(step: &Step) -> Result<Vec<Action>> {
        step.actions
            .actions_at_start
            .iter()
            .map(|raw| {
                Ok(match Operation::deserialize(raw)? {
                    Operation::Assign {
                        room_slot_id,
                        char_inst_id_list,
                    } => Action::Assign(room_slot_id, char_inst_id_list),
                    Operation::Manufacture {
                        room_slot_id,
                        target_formula_id,
                        solution_count,
                    } => Action::Formula(room_slot_id, target_formula_id, Some(solution_count)),
                    Operation::Strategy { slot_id, strategy } if strategy == "O_GOLD" => {
                        Action::TradeGold(slot_id)
                    }
                    Operation::Strategy { slot_id, strategy } if strategy == "O_DIAMOND" => {
                        Action::TradeOrundum(slot_id)
                    }
                    _ => bail!("unexpected shift start action"),
                })
            })
            .collect()
    }

    #[derive(Default, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub(super) struct Verified {
        shifts: usize,
        actions: usize,
        deliveries: usize,
        pub(super) drones_spent: i64,
        natural_drones_recovered: i64,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        handovers: Vec<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        timeline: Option<timeline::Timeline>,
    }

    impl Model<'_> {
        pub(super) fn replay_action(
            &self,
            state: &mut PlayerState,
            raw: &Value,
            now: i64,
            start: bool,
            rooms: &mut BTreeSet<String>,
            stats: &mut Verified,
        ) -> Result<()> {
            let action = Operation::deserialize(raw)?;
            let at_start = matches!(
                &action,
                Operation::Assign { .. }
                    | Operation::Manufacture { .. }
                    | Operation::Strategy { .. }
            );
            ensure!(at_start == start, "action at wrong end of shift");
            match action {
                Operation::Assign {
                    room_slot_id,
                    char_inst_id_list,
                } => {
                    let before = Self::staff_rosters(state);
                    let result = rules::assign_char(
                        state,
                        self.tick.package,
                        now,
                        &room_slot_id,
                        &char_inst_id_list,
                    )?;
                    ensure!(
                        result.changed && result.reject.is_none(),
                        "staff change rejected"
                    );
                    let after = Self::staff_rosters(state);
                    ensure!(
                        self.options.daily.preserves_staff(&before, &after),
                        "locked operator moved"
                    );
                    for (id, roster) in before {
                        if after.get(&id) != Some(&roster) {
                            ensure!(
                                self.rooms.iter().any(|r| r.id == id && r.auto_assignment),
                                "locked staff changed: {id}"
                            );
                            rooms.insert(id);
                        }
                    }
                }
                Operation::Manufacture {
                    room_slot_id,
                    target_formula_id,
                    solution_count,
                } => {
                    if matches!(
                        self.options.room_production.get(&room_slot_id),
                        Some(Production::Mode(ProductionMode::Keep))
                    ) {
                        ensure!(
                            current_formula(state, &room_slot_id).as_ref()
                                == Some(&target_formula_id),
                            "锁定房间 {room_slot_id} 的配方发生了变化"
                        );
                    }
                    let result = rules::change_manufacture_solution(
                        state,
                        self.tick.package,
                        self.tick.formulas,
                        &room_slot_id,
                        &target_formula_id,
                        solution_count,
                        self.input_capacity,
                        now,
                    )?;
                    ensure!(result.accepted, "manufacturing change rejected");
                    self.refresh_factory(state, &[room_slot_id], now)?;
                }
                Operation::Strategy { slot_id, strategy } => {
                    ensure!(
                        !self.options.daily.fixed_trades.contains(&slot_id),
                        "locked strategy changed: {slot_id}"
                    );
                    let result = rules::trading::change_strategy_with_constants(
                        state,
                        self.trading,
                        &slot_id,
                        &strategy,
                    )?;
                    ensure!(result.changed, "trading strategy rejected");
                }
                Operation::Collect {
                    room_slot_id_list,
                    supplement,
                } => {
                    self.collect(state, &room_slot_id_list, supplement, now)?;
                }
                Operation::Deliver { slot_id, order_id } => {
                    let receipt = self.deliver_order(state, now, &slot_id, order_id)?;
                    ensure!(
                        receipt.is_some_and(|o| o.inst_id == Some(order_id)),
                        "order not delivered"
                    );
                    ensure!(
                        state.inventory_count(GOLD_BAR) >= self.reserve,
                        "gold reserve violated"
                    );
                    stats.deliveries += 1;
                }
                Operation::TradeBoost {
                    slot_id,
                    order_id,
                    cost,
                } => {
                    let effect = self.accelerate_trade(state, &slot_id, order_id, cost, now)?;
                    ensure!(
                        effect.applied && effect.drone_cost == cost && cost > 0,
                        "invalid trade acceleration"
                    );
                    stats.drones_spent += cost;
                }
                Operation::FactoryBoost { slot_id, cost } => {
                    let effect = self.accelerate_factory(state, &slot_id, cost, now)?;
                    ensure!(
                        effect.applied
                            && effect.drone_cost > 0
                            && cost.is_none_or(|v| v == effect.drone_cost),
                        "invalid factory acceleration"
                    );
                    stats.drones_spent += effect.drone_cost;
                }
            }
            stats.actions += 1;
            Ok(())
        }

        pub(super) fn verify(
            &self,
            opening: &PlayerState,
            plan: &Node,
            enforce: bool,
        ) -> Result<Verified> {
            let mut state = opening.fork();
            let mut stats = Verified::default();
            if enforce && self.with_details && self.options.daily.timeline {
                stats.timeline = Some(timeline::Timeline::default());
            }
            let mut staff_rooms = 0;
            let mut materials = BTreeMap::<String, i64>::new();
            let initial = self.balances(&mut state)?;
            let mut balances = initial;
            for step in plan.steps.iter() {
                let shift = step.shift;
                let index = stats.shifts + 1;
                let actions = &step.actions;
                ensure!(
                    shift.can_plan() || actions.actions_at_start.is_empty(),
                    "shift {index}: offline planning"
                );
                ensure!(
                    shift.visit_at_end || actions.operations_at_end.is_empty(),
                    "shift {index}: offline settlement"
                );
                let mut changed = BTreeSet::new();
                let inputs = self
                    .options
                    .orundum
                    .as_ref()
                    .filter(|_| enforce && shift.visit_at_end)
                    .into_iter()
                    .flat_map(|o| self.formulas[&o.formula].costs.iter())
                    .filter(|c| c.count > 0 && c.ty != "GOLD")
                    .map(|c| (c.id.clone(), state.inventory_count(&c.id)))
                    .collect::<BTreeMap<_, _>>();
                let drones = drone_balance(&mut state);
                let spent = stats.drones_spent;
                // 取复演前后的真实岗位，连同跨房调动隐式腾出的座位一起显示。
                let initial_staff = (self.with_details && enforce && step.staff_rooms_changed > 0)
                    .then(|| Self::staff_rosters(&mut state));
                for (i, raw) in actions.actions_at_start.iter().enumerate() {
                    self.replay_action(
                        &mut state,
                        raw,
                        shift.start,
                        true,
                        &mut changed,
                        &mut stats,
                    )
                    .with_context(|| format!("shift {index} start action {}", i + 1))?;
                    ensure!(
                        !enforce || self.options.daily.funds_available(&mut state),
                        "shift {index}: crossed material floor at opening"
                    );
                }
                ensure!(
                    changed.len() == step.staff_rooms_changed
                        && self
                            .options
                            .max_staff_rooms_per_shift
                            .is_none_or(|limit| changed.len() <= limit),
                    "shift {index}: staff count mismatch"
                );
                if let Some(initial) = initial_staff {
                    let final_staff = Self::staff_rosters(&mut state);
                    for room in &changed {
                        let before = &initial[room];
                        let after = &final_staff[room];
                        if before != after {
                            stats.handovers.push(json!({
                                "at": shift.start, "slot": room, "before": before, "after": after
                            }));
                        }
                    }
                }
                staff_rooms += changed.len();
                if enforce && shift.can_plan() {
                    for room in &self.rooms {
                        if let Some(recipe) = &room.production.mandatory {
                            ensure!(
                                current_formula(&mut state, &room.id).as_ref() == Some(recipe),
                                "shift {index}: required recipe missing"
                            );
                        }
                    }
                }
                let trace_opening = stats.timeline.as_ref().map(|_| state.fork());
                self.tick(&mut state, shift.end)?;
                if let (Some(trace), Some(opening)) = (&mut stats.timeline, trace_opening) {
                    trace.before_settlement(self, opening, &mut state, shift);
                }
                let recovered = drone_balance(&mut state).saturating_sub(drones).max(0);
                stats.natural_drones_recovered =
                    stats.natural_drones_recovered.saturating_add(recovered);
                for (i, raw) in actions.operations_at_end.iter().enumerate() {
                    self.replay_action(&mut state, raw, shift.end, false, &mut changed, &mut stats)
                        .with_context(|| format!("shift {index} end action {}", i + 1))?;
                    ensure!(
                        !enforce || self.options.daily.funds_available(&mut state),
                        "shift {index}: crossed material floor at settlement"
                    );
                }
                let used = stats.drones_spent - spent;
                let left = drone_balance(&mut state);
                if let Some(trace) = &mut stats.timeline {
                    trace.after_settlement(self, &mut state, shift, used);
                }
                ensure!(
                    used == 0 || left >= self.options.daily.reserve_drones,
                    "shift {index}: crossed reserved drone stock"
                );
                ensure!(
                    self.options
                        .max_drones_per_shift
                        .is_none_or(|limit| used <= limit)
                        && drones.saturating_add(recovered).saturating_sub(used) == left,
                    "shift {index}: drone balance mismatch"
                );
                if enforce && self.drain_natural_drones {
                    ensure!(
                        stats.drones_spent <= stats.natural_drones_recovered,
                        "shift {index}: spent opening stock or future drones"
                    );
                }
                let mut costs = BTreeMap::new();
                for (id, amount) in inputs {
                    let cost = amount.saturating_sub(state.inventory_count(&id));
                    if cost > 0 {
                        let total = materials.entry(id.clone()).or_default();
                        *total = total.saturating_add(cost);
                        costs.insert(id, cost);
                    }
                }
                let before = balances;
                balances = self.balances(&mut state)?;
                if let Some(detail) = &step.details {
                    ensure!(
                        (0..3).all(|i| balances[i].saturating_sub(before[i])
                            == [detail.net_lmd, detail.net_exp, detail.net_orundum][i])
                            && detail.gold_bars == state.inventory_count(GOLD_BAR)
                            && detail.drones_spent == used
                            && detail.natural_drones_recovered == recovered
                            && detail.drones_left == left
                            && detail.orundum_materials_spent == costs,
                        "shift {index}: resource summary mismatch"
                    );
                }
                stats.shifts += 1;
            }
            ensure!(
                (0..3).all(|i| balances[i].saturating_sub(initial[i])
                    == [plan.lmd, plan.exp, plan.orundum][i])
                    && state.inventory_count(GOLD_BAR) == plan.bars
                    && stats.deliveries == plan.orders
                    && stats.drones_spent == plan.drones
                    && stats.natural_drones_recovered == plan.recovered
                    && materials == plan.orundum_materials_spent,
                "plan totals mismatch"
            );
            ensure!(
                staff_rooms == plan.staff_room_changes,
                "staff-change total mismatch"
            );
            if enforce {
                ensure!(
                    self.options
                        .max_total_staff_room_changes
                        .is_none_or(|limit| staff_rooms <= limit),
                    "total staff-change limit exceeded"
                );
                ensure!(
                    self.targets(plan)
                        .iter()
                        .all(|(_, target, got)| got >= target),
                    "final targets missed"
                );
                let budget = if self.drain_natural_drones {
                    stats.natural_drones_recovered
                } else {
                    self.options.max_drones
                };
                ensure!(stats.drones_spent <= budget, "drone budget exceeded");
                if let Some(o) = &self.options.orundum {
                    ensure!(
                        o.material_budget
                            .iter()
                            .all(|(id, limit)| materials.get(id).unwrap_or(&0) <= limit),
                        "material budget exceeded"
                    );
                }
            }
            let mut expected = plan.state.fork();
            for key in [
                &["status"][..],
                &["building"],
                &["inventory"],
                &[dtnext_rules_core::ext::EXT, "building"],
            ] {
                ensure!(
                    state.get(key) == expected.get(key),
                    "replayed state mismatch in {}",
                    key.join(".")
                );
            }
            Ok(stats)
        }
    }
}

mod timeline {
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
}
