use super::*;

/// One exact action prefix in a single immutable parent frame. Equality
/// includes action order and identities; no branch state is approximated.
pub(super) struct OpeningPrefix {
    pub(super) start: i64,
    pub(super) actions: Vec<Action>,
    pub(super) state: PlayerState,
    pub(super) staff_rooms: BTreeSet<String>,
    pub(super) applied: Vec<Value>,
}

impl OpeningPrefix {
    fn apply(
        state: &mut PlayerState,
        actions: &[Action],
        start: i64,
        cached: &mut Option<Self>,
        mut extend: impl FnMut(
            &mut PlayerState,
            &[Action],
            i64,
            &mut BTreeSet<String>,
            &mut Vec<Value>,
        ) -> Result<bool>,
    ) -> Result<Option<(Vec<Value>, usize)>> {
        let (prefix, last) = actions.split_at(actions.len().saturating_sub(1));
        if prefix.is_empty() {
            let mut staff_rooms = BTreeSet::new();
            let mut applied = Vec::new();
            return Ok(
                extend(state, actions, start, &mut staff_rooms, &mut applied)?
                    .then_some((applied, staff_rooms.len())),
            );
        }
        if cached
            .as_ref()
            .is_none_or(|known| known.start != start || known.actions != prefix)
        {
            let mut staff_rooms = BTreeSet::new();
            let mut applied = Vec::new();
            if !extend(state, prefix, start, &mut staff_rooms, &mut applied)? {
                return Ok(None);
            }
            *cached = Some(Self {
                start,
                actions: prefix.to_vec(),
                state: state.fork(),
                staff_rooms,
                applied,
            });
        } else if let Some(known) = cached {
            *state = known.state.fork();
        }
        let known = cached.as_ref().expect("a successful opening has a prefix");
        let mut staff_rooms = known.staff_rooms.clone();
        let mut applied = known.applied.clone();
        Ok(extend(state, last, start, &mut staff_rooms, &mut applied)?
            .then_some((applied, staff_rooms.len())))
    }
}

impl Model<'_> {
    pub(super) fn staff_rosters(state: &mut PlayerState) -> BTreeMap<String, Vec<i64>> {
        state
            .object_keys(&["building", "roomSlots"])
            .unwrap_or_default()
            .into_iter()
            .map(|slot| {
                let mut roster = room_ids(state, &slot);
                // 追加空位不算换人；岗位顺序仍要比较。
                while roster.last() == Some(&-1) {
                    roster.pop();
                }
                (slot, roster)
            })
            .collect()
    }

    pub(super) fn apply_actions(
        &self,
        state: &mut PlayerState,
        actions: &[Action],
        start: i64,
    ) -> Result<Option<(Vec<Value>, usize)>> {
        let mut staff_rooms = BTreeSet::new();
        let mut applied = Vec::new();
        Ok(self
            .extend_actions(state, actions, start, &mut staff_rooms, &mut applied)?
            .then_some((applied, staff_rooms.len())))
    }

    fn extend_actions(
        &self,
        state: &mut PlayerState,
        actions: &[Action],
        start: i64,
        staff_rooms: &mut BTreeSet<String>,
        applied: &mut Vec<Value>,
    ) -> Result<bool> {
        for action in actions {
            let before = matches!(action, Action::Assign(..)).then(|| Self::staff_rosters(state));
            let changed = match action {
                Action::Assign(slot, ids) => {
                    let outcome = rules::assign_char(state, Some(self.package), start, slot, ids)?;
                    if outcome.reject.is_some() {
                        return Ok(false);
                    }
                    outcome.changed
                }
                Action::Formula(slot, id, count) => {
                    let outcome = rules::change_manufacture_solution(
                        state,
                        self.tick.package,
                        self.tick.formulas,
                        slot,
                        id,
                        count.unwrap_or(self.input_capacity),
                        self.input_capacity,
                        start,
                    )?;
                    if !outcome.accepted {
                        return Ok(false);
                    }
                    self.refresh_factory(state, std::slice::from_ref(slot), start)?;
                    true
                }
                Action::TradeGold(slot) | Action::TradeOrundum(slot) => {
                    let strategy = if matches!(action, Action::TradeGold(_)) {
                        "O_GOLD"
                    } else {
                        "O_DIAMOND"
                    };
                    let outcome = rules::trading::change_strategy_with_constants(
                        state,
                        self.trading,
                        slot,
                        strategy,
                    )?;
                    if !outcome.room_found
                        || state
                            .get_str(&["building", "rooms", "TRADING", slot, "strategy"])
                            .as_deref()
                            != Some(strategy)
                    {
                        return Ok(false);
                    }
                    outcome.changed
                }
            };
            if changed {
                if !self.options.daily.funds_available(state) {
                    return Ok(false);
                }
                applied.push(action.json(self.input_capacity));
                if let Some(before) = before {
                    let after = Self::staff_rosters(state);
                    if !self.options.daily.preserves_staff(&before, &after) {
                        return Ok(false);
                    }
                    staff_rooms.extend(
                        before
                            .into_iter()
                            .filter(|(slot, roster)| after.get(slot) != Some(roster))
                            .map(|(slot, _)| slot),
                    );
                    if self
                        .options
                        .max_staff_rooms_per_shift
                        .is_some_and(|cap| staff_rooms.len() > cap)
                    {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    pub(super) fn staff_limit(&self, parent: &Node) -> usize {
        let per_shift = self.options.max_staff_rooms_per_shift.unwrap_or(usize::MAX);
        self.options
            .max_total_staff_room_changes
            .map_or(per_shift, |cap| {
                per_shift.min(cap.saturating_sub(parent.staff_room_changes))
            })
    }

    pub(super) fn evaluate(
        &self,
        parent: &Node,
        actions: &[Action],
        shift: Shift,
        drone_budget: i64,
        enforce_production: bool,
        orundum_active: Option<bool>,
    ) -> Result<Option<Node>> {
        self.evaluate_with_opening(
            parent,
            actions,
            shift,
            drone_budget,
            enforce_production,
            orundum_active,
            None,
            None,
        )
    }

    /// 证明只可在班初动作全部结算后，用必要条件排除分支。
    pub(super) fn evaluate_with_opening(
        &self,
        parent: &Node,
        actions: &[Action],
        shift: Shift,
        drone_budget: i64,
        enforce_production: bool,
        orundum_active: Option<bool>,
        opening_feasible: Option<&mut dyn FnMut(&mut PlayerState) -> bool>,
        opening_prefix: Option<&mut Option<OpeningPrefix>>,
    ) -> Result<Option<Node>> {
        let Shift {
            start,
            end,
            visit_at_end,
            ..
        } = shift;
        debug_assert!(shift.can_plan() || (actions.is_empty() && orundum_active.is_none()));
        let manage_orundum = enforce_production && self.options.orundum.is_some();
        let mut next = parent.fork();
        let state = &mut next.state;
        let [lmd_before, exp_before, orundum_before] = self.balances(state)?;
        let orundum_inputs = self
            .options
            .orundum
            .as_ref()
            .filter(|_| manage_orundum && visit_at_end)
            .map(|plan| {
                self.formulas[&plan.formula]
                    .costs
                    .iter()
                    .filter(|cost| cost.count > 0 && cost.ty != "GOLD")
                    .map(|cost| (cost.id.as_str(), state.inventory_count(&cost.id)))
                    .collect::<BTreeMap<_, _>>()
            })
            .unwrap_or_default();
        let mut required = Vec::new();
        if enforce_production && shift.can_plan() {
            for room in &self.rooms {
                if let Some(recipe) = &room.production.mandatory {
                    let active =
                        state.get_i64(&["building", "rooms", "MANUFACTURE", &room.id, "state"])
                            == Some(1);
                    if !active || current_formula(state, &room.id).as_ref() != Some(recipe) {
                        required.push(Action::Formula(room.id.clone(), recipe.clone(), None));
                    }
                }
            }
        }
        if let Some(active) = orundum_active {
            self.orundum_start_actions(
                state,
                active,
                &parent.orundum_materials_spent,
                parent.orundum,
                &mut required,
            );
        }
        required.extend_from_slice(actions);
        let actions = match opening_prefix {
            Some(prefix) => OpeningPrefix::apply(
                state,
                &required,
                start,
                prefix,
                |s, steps, at, rooms, applied| self.extend_actions(s, steps, at, rooms, applied),
            )?,
            None => self.apply_actions(state, &required, start)?,
        };
        let Some((applied, staff_rooms_changed)) = actions else {
            return Ok(None);
        };
        if staff_rooms_changed > self.staff_limit(parent) {
            return Ok(None);
        }
        if opening_feasible.is_some_and(|check| !check(state)) {
            return Ok(None);
        }
        next.staff_room_changes += staff_rooms_changed;
        let before_tick = drone_balance(state);
        self.tick(state, end)?;
        let recovered = drone_balance(state).saturating_sub(before_tick).max(0);
        next.recovered = next.recovered.saturating_add(recovered);

        let (end_ops, deliveries, used, orundum_drones) = if visit_at_end {
            let collect: Vec<_> = self
                .rooms
                .iter()
                .filter(|r| r.kind == "MANUFACTURE")
                .filter(|room| {
                    current_formula(state, &room.id).is_some_and(|id| {
                        self.formulas.get(&id).is_some_and(|f| {
                            f.item_id == GOLD_BAR
                                || room.production.enabled && free_formula(f)
                                || manage_orundum
                                    && self.options.orundum.as_ref().is_some_and(|o| {
                                        o.manufacture_slot == room.id && o.formula == id
                                    })
                        })
                    })
                })
                .map(|r| r.id.clone())
                .collect();
            if !collect.is_empty() {
                self.collect(state, &collect, 1, end)?;
            }
            let mut end_ops = Vec::new();
            if !collect.is_empty() {
                end_ops.push(collect_action(&collect));
            }
            let mut deliveries = self.deliver(state, end)?;
            if manage_orundum {
                deliveries.extend(self.deliver_orundum(state, end, None)?);
            }
            end_ops.extend(deliveries.iter().map(delivery_action));
            // 满仓时溢出的无人机不能消费，也不能借用后续班次才会恢复的量。
            let allowance = if self.drain_natural_drones {
                drone_budget.min(next.recovered)
            } else {
                drone_budget
            };
            let available = allowance
                .saturating_sub(next.drones)
                .min(
                    drone_balance(state)
                        .saturating_sub(self.options.daily.reserve_drones)
                        .max(0),
                )
                .min(self.options.max_drones_per_shift.unwrap_or(i64::MAX));
            let (used, orundum_drones) = if available > 0 {
                let (boost, orundum_drones) = self.boost_visit(
                    state,
                    end,
                    available,
                    manage_orundum.then(|| orundum_before.saturating_sub(parent.orundum)),
                )?;
                *state = boost.state;
                end_ops.extend(boost.actions);
                deliveries.extend(boost.deliveries);
                (boost.cost, orundum_drones)
            } else {
                (0, 0)
            };
            (end_ops, deliveries, used, orundum_drones)
        } else {
            (Vec::new(), Vec::new(), 0, 0)
        };
        next.drones += used;
        let [lmd, exp, orundum] = self.balances(state)?;
        let lmd_delta = lmd.saturating_sub(lmd_before);
        next.lmd = next.lmd.saturating_add(lmd_delta);
        let exp_delta = exp
            .checked_sub(exp_before)
            .ok_or_else(|| anyhow::anyhow!("班次经验差额超出精确验证的数值范围"))?;
        next.exp = next
            .exp
            .checked_add(exp_delta)
            .ok_or_else(|| anyhow::anyhow!("累计经验差额超出精确验证的数值范围"))?;
        let orundum_delta = orundum.saturating_sub(orundum_before);
        next.orundum = next.orundum.saturating_add(orundum_delta);
        let orundum_materials_spent: BTreeMap<_, _> = orundum_inputs
            .into_iter()
            .filter_map(|(id, before)| {
                let spent = before.saturating_sub(state.inventory_count(id));
                (spent > 0).then(|| (id.to_owned(), spent))
            })
            .collect();
        for (id, &spent) in &orundum_materials_spent {
            let total = next.orundum_materials_spent.entry(id.clone()).or_default();
            *total = total.saturating_add(spent);
            if self
                .options
                .orundum
                .as_ref()
                .and_then(|o| o.material_budget.get(id))
                .is_some_and(|limit| *total > *limit)
            {
                return Ok(None);
            }
        }
        next.bars = state.inventory_count(GOLD_BAR);
        if manage_orundum && !self.options.daily.funds_available(state) {
            return Ok(None);
        }
        if next.bars < self.reserve {
            return Ok(None);
        }
        next.orders += deliveries.len();
        next.changes += applied.len();
        let details = self.with_details.then(|| ShiftDetail {
            net_lmd: lmd_delta,
            net_exp: exp_delta,
            net_orundum: orundum_delta,
            gold_bars: next.bars,
            orundum_drones,
            orundum_materials_spent,
            deliver_at_end: deliveries,
            drones_spent: used,
            natural_drones_recovered: recovered,
            drones_left: drone_balance(state),
        });
        next.steps.push(Step {
            shift,
            staff_rooms_changed,
            actions: Rc::new(ShiftActions {
                actions_at_start: applied,
                operations_at_end: end_ops,
            }),
            details,
        });
        Ok(Some(next))
    }
}
