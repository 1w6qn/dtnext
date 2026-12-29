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
            ensure!(self.meets_targets(plan), "final targets missed");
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
