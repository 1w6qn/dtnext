use super::*;
use branches::{Branches, Step};

impl ProofPlan<'_> {
    pub(super) fn explore(
        &self,
        model: &mut Model<'_>,
        initial: Node,
        bounds: &RootBounds,
        incumbent: &mut Incumbent,
        claimed_rank: Option<Rank>,
        stats: &mut Evaluations,
    ) -> Result<Exploration> {
        let mut exploration = self.start_exploration(model, initial, bounds, incumbent)?;
        let mut cache = VecDeque::<Completed>::new();
        let branches = Branches::new(self, bounds);
        while !exploration.stack.is_empty() {
            let depth = exploration.stack.len() - 1;
            let frame = &mut exploration.stack[depth];
            self.check_frame(
                model,
                bounds,
                incumbent,
                stats,
                depth,
                frame,
                exploration.scope_recipe_ceiling,
            );
            let (choice, ticket) = match branches.next(model, depth, frame, incumbent, stats) {
                Step::Candidate(choice, ticket) => (choice, ticket),
                Step::Pruned => continue,
                Step::Interrupted { cutoff, remaining } => {
                    exploration.cutoff = cutoff;
                    exploration.budget_ceiling = remaining;
                    break;
                }
                Step::Exhausted => {
                    let completed = exploration.stack.pop().unwrap();
                    stats.prunes.merge(&completed.prunes, true);
                    if !self.request.unpruned {
                        if cache.len() == 256 {
                            cache.pop_front();
                        }
                        cache.push_back(Completed {
                            depth,
                            node: completed.node,
                        });
                    }
                    continue;
                }
            };
            let Some(child) = branches.evaluate(model, depth, frame, choice, stats)? else {
                continue;
            };
            if depth + 1 == self.shifts.len() {
                incumbent.consider(model, child.node);
                if let (Some(claim), Some(candidate)) = (claimed_rank, &incumbent.best) {
                    let actual = model.rank(candidate, true);
                    ensure!(
                        actual <= claim,
                        "counterexample to claimed optimal rank: {actual:?} > {claim:?}"
                    );
                }
            } else if cache.iter().any(|done| {
                done.covers(
                    depth + 1,
                    &child.node,
                    model.options.max_total_staff_room_changes.is_some(),
                )
            }) {
                stats.merged += 1;
            } else {
                if depth == 0 && self.scoped() {
                    exploration.active_root_digits = ticket;
                }
                let mut next = self.frame(model, child.node, depth + 1)?;
                if depth == 0 && exploration.exact_first && self.shifts.len() == 2 {
                    exploration.tail_radices = Some(next.radix.clone());
                    if let Some(scope) = self.tail() {
                        next.enter_cell(scope)?;
                    }
                }
                next.final_recipe_ranks = child.recipes.allowed_ranks();
                next.opening_factory_minimums = child.factory_floors;
                next.final_factory_frame = true;
                if depth == 0 {
                    self.second_visit(model, bounds, &mut next);
                    stats.first_boundary.admitted_second_visits += 1;
                }
                exploration.stack.push(next);
            }
        }
        // 未弹出的帧仅从根帧计入初始赤金约束。
        for (depth, frame) in exploration.stack.iter().enumerate() {
            stats.prunes.merge(&frame.prunes, depth == 0);
        }
        Ok(exploration)
    }

    fn start_exploration(
        &self,
        model: &mut Model<'_>,
        initial: Node,
        bounds: &RootBounds,
        incumbent: &Incumbent,
    ) -> Result<Exploration> {
        let mut root = self.frame(model, initial, 0)?;
        let scope = self.request.root_cell.as_ref();
        if let Some(scope) = scope {
            root.enter_cell(scope)?;
        }
        let scope_recipe_ceiling = scope.and_then(|scope| {
            let (work, cases) = bounds.work().zip(bounds.recipes())?;
            root.scoped_recipe_ceiling(scope, model, work, &cases.ranks)
        });
        let cell_radices = self.scoped().then(|| root.radix.clone());
        let exact_first = scope.is_some_and(|scope| scope.is_fixed_vector(&root.radix));
        self.configure_root(model, bounds, incumbent, &mut root)?;
        let mut stack = vec![root];
        if let Some(retained) = &self.retained {
            self.restore_frontier(model, bounds, retained, &mut stack)?;
        }
        Ok(Exploration {
            stack,
            scope_recipe_ceiling,
            cell_radices,
            exact_first,
            tail_radices: None,
            active_root_digits: None,
            cutoff: "budget",
            budget_ceiling: None,
        })
    }

    fn configure_root(
        &self,
        model: &Model<'_>,
        bounds: &RootBounds,
        incumbent: &Incumbent,
        root: &mut Frame,
    ) -> Result<()> {
        let pool = &self.pool;
        if let Some(req) = &bounds.opening_gold {
            if let Some(witness) = &incumbent.best {
                let choices = witness.witness.choices();
                ensure!(
                    choices
                        .first()
                        .is_some_and(|choice| root.witness_meets_gold_roles(choice, pool, req)),
                    "verified witness contradicts the Gold opening requirement"
                );
            }
            root.opening_gold = Some(req.clone());
            root.require_gold_recipes(model);
        }
        if let Some(requirement) = bounds
            .independent_opening_trade
            .as_ref()
            .filter(|p| p.first_new_required > 0)
        {
            if let Some(witness) = &incumbent.best {
                let actions = witness.witness.choices();
                let (holder, sites) = (&requirement.holder, &requirement.stations);
                ensure!(
                    actions.first().is_some_and(|first| root
                        .rooms
                        .iter()
                        .filter(|r| sites.contains(&r.id))
                        .any(|r| first
                            .assigned_crew(&r.id)
                            .map(|crew| crew.contains(holder))
                            .unwrap_or_else(|| r
                                .current
                                .iter()
                                .any(|&digit| pool.get(digit) == Some(holder))))),
                    "verified witness contradicts the first new premium floor"
                );
            }
            root.final_premium = Some((
                requirement.holder,
                requirement.first_new_required,
                requirement.stations.clone(),
            ));
            root.requires_fresh_boundary_lock = requirement.requires_fresh_boundary_lock;
        }
        if self.order >= 4 && !self.resumed() {
            let cases = bounds.recipes();
            root.opening_factory_minimums =
                cases.and_then(|cases| cases.minimum_opening_rates.clone());
            root.first_factory_pairs =
                cases.and_then(|cases| cases.minimum_first_rates_by_pair.clone());
            root.improvement_factory_pairs =
                cases.and_then(|cases| cases.improvement_pairs.clone());
        }
        Ok(())
    }

    fn restore_frontier(
        &self,
        model: &mut Model<'_>,
        bounds: &RootBounds,
        progress: &Frontier,
        stack: &mut Vec<Frame>,
    ) -> Result<()> {
        for (i, choice) in progress.path.iter().enumerate() {
            let parent = stack.last().unwrap();
            ensure!(
                parent.accepts(choice, &self.pool, model.staff_limit(&parent.node)),
                "前沿路径第 {} 班不是合法选择",
                i + 1
            );
            let child = parent
                .evaluate(model, choice.clone(), self.shifts[i], self.budget)?
                .ok_or_else(|| anyhow::anyhow!("无法重放搜索前沿"))?;
            let mut next = self.frame(model, child, i + 1)?;
            if i == 0 && bounds.opening_gold.is_some() {
                self.second_visit(model, bounds, &mut next);
            }
            stack.push(next);
        }
        for (frame, cursor) in stack.iter_mut().zip(&progress.cursors) {
            ensure!(
                frame.radix.len() == cursor.digits.len()
                    && frame.radix.iter().zip(&cursor.digits).all(|(n, d)| d < n),
                "搜索前沿游标越界"
            );
            frame.digits.clone_from(&cursor.digits);
            frame.done = cursor.done;
        }
        Ok(())
    }

    fn second_visit(&self, model: &Model<'_>, bounds: &RootBounds, next: &mut Frame) {
        if bounds.opening_gold.is_some() {
            next.no_repeat_premium =
                Frame::repeat_premium_ban(bounds.opening_gold.as_ref(), &mut next.node.state);
            next.require_gold_recipes(model);
        }
        next.final_premium = bounds
            .envelope
            .as_ref()
            .zip(bounds.opening_premium())
            .and_then(|(env, prem)| {
                env.required_final_premium_stations(
                    model,
                    prem,
                    &mut next.node,
                    self.shifts[1],
                    &self.pool,
                )
            });
    }

    fn check_frame(
        &self,
        model: &Model<'_>,
        bounds: &RootBounds,
        incumbent: &Incumbent,
        stats: &mut Evaluations,
        depth: usize,
        frame: &mut Frame,
        scope_recipe_ceiling: Option<Option<Rank>>,
    ) {
        if frame.done {
            return;
        }
        let newly_checked_second = depth == 1 && frame.ceiling.is_none();
        if depth == 0 {
            frame.ceiling = match scope_recipe_ceiling {
                Some(Some(rank)) => bounds.ceiling.as_ref().map(|bound| bound.rank.min(rank)),
                Some(None) => {
                    frame.done = true;
                    None
                }
                None => bounds.ceiling.as_ref().map(|bound| bound.rank),
            };
        } else if let (Some(env), None) = (&bounds.envelope, frame.ceiling) {
            self.check_child(
                model,
                bounds,
                env,
                depth,
                frame,
                incumbent,
                &mut stats.first_boundary,
            );
        }
        if frame.done
            || frame
                .remaining_ceiling()
                .zip(incumbent.best.as_ref())
                .is_some_and(|(top, old)| top <= model.rank(old, true))
        {
            frame.done = true;
            if newly_checked_second {
                stats.first_boundary.second_bound_cuts += 1;
            }
            stats.pruned += 1;
        }
    }

    fn check_child(
        &self,
        model: &Model<'_>,
        bounds: &RootBounds,
        bound: &Envelope,
        depth: usize,
        frame: &mut Frame,
        incumbent: &Incumbent,
        first_boundary: &mut FirstTurnBoundary,
    ) {
        let shifts = self.shifts;
        let deadline = self.deadline;
        let newly_checked_second = depth == 1;
        let mut top = self.ceiling_at(model, &frame.node, bound, depth, None);
        if newly_checked_second && shifts.len() == 2 && !expired(deadline) {
            if let Some(reduction) = bounds.ceiling.as_ref().and_then(|root| {
                bound.tighten_terminal_cash_after_receipts(
                    model,
                    &frame.node,
                    shifts[depth],
                    root,
                    &mut top,
                )
            }) {
                first_boundary.second_frames_with_gross_cash_caps += 1;
                first_boundary.greatest_gross_cash_cap_reduction = first_boundary
                    .greatest_gross_cash_cap_reduction
                    .max(reduction);
            }
        }
        frame.ceiling = Some(top.rank);

        frame.done = !top.possible
            || model
                .targets(&top.top)
                .iter()
                .any(|(_, goal, got)| got < goal);
        if newly_checked_second && shifts.len() == 2 && !frame.done && !expired(deadline) {
            let already = frame.final_premium.as_ref().map_or(0, |p| p.1);
            let cash = bound.final_premiums_from_real_cash_and_gold(
                model,
                &mut frame.node,
                shifts[depth],
                &self.pool,
                top.qualified_gold_upper,
                bounds
                    .ceiling
                    .as_ref()
                    .map(|root| root.qualified_gold_upper),
                already,
            );
            if merge_final_premium(&mut frame.final_premium, cash) {
                first_boundary.second_frames_with_actual_trade_floors += 1;
            }
            if let Some(rank) = incumbent.best.as_ref().map(|old| model.rank(old, true)) {
                if top.rank > rank {
                    let score = bound.final_premium_stations_for_score(
                        model,
                        &mut frame.node,
                        shifts[depth],
                        &self.pool,
                        &top,
                        rank,
                    );
                    merge_final_premium(&mut frame.final_premium, score);
                }
            }
        }
        if newly_checked_second && !frame.done && frame.final_factory_frame {
            let floors = top
                .recipe_cases
                .as_ref()
                .and_then(|c| c.minimum_opening_rates.as_deref());
            if floors.is_some_and(|rows| rows.iter().flatten().flatten().any(|&rate| rate > 0)) {
                first_boundary.second_frames_with_actual_factory_floors += 1;
                frame.opening_factory_minimums =
                    combine_factory_floors(frame.opening_factory_minimums.take(), floors);
            }
        }
        frame.recipe_cases = top.recipe_cases;
        if newly_checked_second && frame.done && top.top.lmd < model.options.min_lmd {
            first_boundary.cuts_below_cash_floor += 1;
            first_boundary.greatest_cash_upper_at_cut = first_boundary
                .greatest_cash_upper_at_cut
                .max(Some(top.top.lmd));
        }
    }
}
