use super::*;

impl Frame {
    pub(super) fn new(
        model: &Model<'_>,
        node: Node,
        pool: &[i64],
        shift: Shift,
        terminal: bool,
    ) -> Result<Self> {
        Self::with_order(model, node, pool, shift, terminal, 4)
    }

    pub(super) fn with_order(
        model: &Model<'_>,
        mut node: Node,
        pool: &[i64],
        shift: Shift,
        terminal: bool,
        order: u32,
    ) -> Result<Self> {
        let mut rooms = Vec::new();
        let mut choices = Vec::new();
        let mut radix = Vec::new();
        let mut modes = vec![None];
        let options = model.options;
        let goal = model.reserve.max(options.end_gold_reserve.unwrap_or(0));
        let mut floors = vec![if terminal { goal } else { model.reserve }];
        if !terminal && shift.visit_at_end && goal > model.reserve {
            floors.push(goal);
        }
        if shift.can_plan() {
            if options.orundum.is_some() {
                modes = vec![Some(false), Some(true)];
            }
            for r in &model.rooms {
                if r.auto_assignment && model.staff_limit(&node) != 0 {
                    let mut seats = room_ids(&mut node.state, &r.id);
                    ensure!(seats.len() <= r.seats, "overcapacity in {}", r.id);
                    seats.resize(r.seats, -1);
                    let current = seats
                        .into_iter()
                        .map(|id| {
                            pool.binary_search(&id)
                                .map_err(|_| anyhow::anyhow!("ineligible occupant in {}", r.id))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    rooms.push(Roster {
                        id: r.id.clone(),
                        production: matches!(r.kind.as_str(), "MANUFACTURE" | "TRADING"),
                        manufacturing: r.kind == "MANUFACTURE",
                        control: r.kind == "CONTROL",
                        current,
                    });
                    radix.extend(std::iter::repeat_n(pool.len(), r.seats));
                }
                if r.kind == "TRADING"
                    && options
                        .orundum
                        .as_ref()
                        .is_none_or(|o| o.trade_slot != r.id)
                    && node
                        .state
                        .get_str(&["building", "rooms", "TRADING", &r.id, "strategy"])
                        .is_some_and(|s| s != "O_GOLD")
                {
                    choices.push(vec![Action::TradeGold(r.id.clone())]);
                }
                if r.kind == "MANUFACTURE" && !r.production.options.is_empty() {
                    let current = current_formula(&mut node.state, &r.id);
                    let active =
                        node.state
                            .get_i64(&["building", "rooms", "MANUFACTURE", &r.id, "state"])
                            == Some(1);
                    let mut recipes = Vec::new();
                    for (i, recipe) in r.production.options.iter().enumerate() {
                        if active && current.as_ref() == Some(recipe) {
                            continue;
                        }
                        if !r.production.enabled
                            && i > 0
                            && (!active || current.as_ref() != r.production.options.first())
                        {
                            continue;
                        }
                        recipes.push(Action::Formula(r.id.clone(), recipe.clone(), None));
                    }
                    if !recipes.is_empty() {
                        choices.push(recipes);
                    }
                }
            }
        }
        // 工厂前缀可排除全部辅助房后缀，已有游标仍须使用原顺序。
        match order {
            1 => rooms.sort_by_key(|r| r.production),
            2 => rooms.sort_by_key(|r| !r.manufacturing),
            5 => rooms.sort_by_key(|r| {
                if r.production && !r.manufacturing {
                    0
                } else if r.control {
                    1
                } else if r.manufacturing {
                    2
                } else {
                    3
                }
            }),
            _ => rooms.sort_by_key(|r| {
                if r.manufacturing {
                    0
                } else if r.production {
                    1
                } else {
                    2
                }
            }),
        }
        // 配方和贸易策略的第零项为不操作。强制配方由 evaluate 统一应用。
        let choices_first = order >= 4;
        if choices_first {
            radix.splice(0..0, choices.iter().map(|row| row.len() + 1));
        } else {
            radix.extend(choices.iter().map(|row| row.len() + 1));
        }
        radix.extend([modes.len(), floors.len()]);
        Ok(Self {
            node,
            opening_action_prefix: RefCell::new(None),
            rooms,
            choices,
            choices_first,
            cell: None,
            opening_gold: None,
            prunes: Prunes::default(),
            cursor_cache: cursor::Cache::default(),
            no_repeat_premium: None,
            final_premium: None,
            requires_fresh_boundary_lock: false,
            gold_recipes: None,
            digits: vec![0; radix.len()],
            radix,
            floors,
            modes,
            done: false,
            ceiling: None,
            recipe_cases: None,
            final_recipe_ranks: None,
            recipe_mask_key: None,
            opening_factory_minimums: None,
            first_factory_pairs: None,
            improvement_factory_pairs: None,
            final_factory_frame: false,
            work_interval_start: shift.start,
            prefix_limits: BTreeMap::new(),
        })
    }

    pub(super) fn enter_cell(&mut self, scope: &RootCell) -> Result<()> {
        let bounds = scope.compile(&self.radix)?;
        self.digits.clone_from(&bounds.lower);
        self.cell = Some(bounds);
        Ok(())
    }

    pub(super) fn outside_cell(&self) -> bool {
        self.cell
            .as_ref()
            .is_some_and(|cell| !cell.contains(&self.digits))
    }

    // 前缀非法时直接跳过其所有后缀；只有最高位进位才算穷尽普通节点。
    pub(super) fn skip_prefix(&mut self, before: &[usize], end: usize) {
        self.digits.clone_from_slice(before);
        self.done = false;
        self.advance(end);
    }

    pub(super) fn advance(&mut self, through: usize) {
        self.digits[through + 1..].fill(0);
        for i in (0..=through).rev() {
            self.digits[i] += 1;
            if self.digits[i] < self.radix[i] {
                self.done = self.outside_cell();
                return;
            }
            self.digits[i] = 0;
        }
        self.done = true;
    }

    pub(super) fn seek_required_seat(&mut self, index: usize, at_or_after: Option<usize>) {
        if self
            .cell
            .as_ref()
            .is_some_and(|cell| index < cell.fixed_prefix_len)
            || at_or_after.is_none()
        {
            if index == 0 {
                self.done = true;
            } else {
                self.advance(index - 1);
            }
        } else if let Some(next) = at_or_after {
            debug_assert!(next > self.digits[index] && next < self.radix[index]);
            self.digits[index] = next;
            self.digits[index + 1..].fill(0);
            self.done = self.outside_cell();
        }
    }

    pub(super) fn remaining_ceiling(&self) -> Option<candidates::Rank> {
        let mut rank = self.ceiling?;
        // After the zero prefix, all remaining choices require at least one
        // optional start action (not counting the mode and delivery floor).
        if self.digits[..self.digits.len() - 2].iter().any(|&d| d != 0) {
            rank.4 = rank.4.min(-(self.node.changes as i128) - 1);
        }
        Some(rank)
    }

    pub(super) fn roster_pick(old: usize, digit: usize) -> usize {
        if digit == 0 {
            old
        } else if digit == old {
            0
        } else {
            digit
        }
    }

    pub(super) fn required_seat_digit(
        pool: &[i64],
        used: &BTreeSet<usize>,
        id: i64,
        old: usize,
        cursor: usize,
    ) -> Option<usize> {
        let member = pool.binary_search(&id).ok()?;
        if member == 0 || used.contains(&member) {
            return None;
        }
        let choice = if member == old { 0 } else { member };
        (choice >= cursor).then_some(choice)
    }

    pub(super) fn next(&mut self, pool: &[i64], cap: usize) -> Option<Choice> {
        self.next_with_cursor(pool, cap, false, None, None, None, None)
            .map(|(choice, _)| choice)
    }
}
