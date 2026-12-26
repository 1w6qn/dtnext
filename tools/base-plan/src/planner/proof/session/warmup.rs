use super::*;

impl ProofPlan<'_> {
    pub(super) fn warm_up(
        &self,
        model: &mut Model<'_>,
        bounds: &mut RootBounds,
        incumbent: &mut Incumbent,
        claimed_rank: Option<Rank>,
        stats: &mut Evaluations,
    ) -> Result<Warmup> {
        let mut warmup = Warmup::default();
        let shifts = self.shifts;
        let options = model.options;
        let limit = self.request.limit;
        let checking = self.checking();
        let resume = self.resumed();
        let unpruned = self.request.unpruned;
        let n = self.pool.len() - 1;
        let single_shift_permutations =
            (0..self.seat_count.min(n)).fold(1usize, |v, i| v.saturating_mul(n - i));
        let allowance = if self.scoped() {
            0
        } else if limit == 0 {
            512
        } else {
            (limit / 2).min(512)
        };
        let large_search = single_shift_permutations > limit.max(20_000);
        let unique_zero_actions = self.budget == 0
            && options.orundum.is_none()
            && options.end_gold_reserve.is_none_or(|r| r <= model.reserve);
        let guide_eligible = !resume
            && self.deadline.is_none()
            && !unpruned
            && !checking
            && large_search
            && self.cap == usize::MAX
            && shifts.iter().all(|s| s.can_plan())
            && unique_zero_actions;
        let seed_reaches_ceiling = bounds.closed(model, incumbent);
        if !resume
            && (large_search || checking)
            && !seed_reaches_ceiling
            && unique_zero_actions
            && allowance >= shifts.len()
            && bounds.ceiling.is_some()
        {
            self.try_zero_actions(
                model,
                bounds.ceiling.as_mut().unwrap(),
                incumbent,
                claimed_rank,
                &mut warmup,
                &mut stats.per_shift,
            )?;
        }
        let allowance = allowance - warmup.first_witness_evaluations;
        let closed_at_root = bounds.closed(model, incumbent);
        if !self.scoped()
            && !resume
            && !checking
            && !unpruned
            && self.request.time_limit_ms.is_some()
            && self.request.seed.is_some()
            && unique_zero_actions
            && self.cap == usize::MAX
            && shifts.iter().all(|s| s.visit_at_end && s.can_plan())
            && shifts.len() <= 4
            && !closed_at_root
        {
            if let Some(best) = &incumbent.best {
                let mut tweaks = guide::Guide::local_witness_search(
                    model,
                    &self.opening,
                    best,
                    shifts[0],
                    bounds.work().map(|w| &w.speed),
                    (allowance / shifts.len()).min(32),
                )?;
                while !expired(self.deadline) {
                    let Some(child) = tweaks.next(
                        model,
                        &self.opening,
                        &self.pool,
                        shifts,
                        &mut stats.per_shift,
                        self.deadline,
                    )?
                    else {
                        break;
                    };
                    warmup.deletion_trials += 1;
                    incumbent.consider(model, child);
                }
            }
        }
        if guide_eligible && !closed_at_root && allowance >= shifts.len() {
            self.guide(
                model,
                bounds,
                incumbent,
                &mut warmup,
                &mut stats.per_shift,
                allowance,
            )?;
        }
        stats.evaluated = stats.per_shift.iter().sum();
        warmup.guided = stats.evaluated - warmup.first_witness_evaluations;
        Ok(warmup)
    }

    fn try_zero_actions(
        &self,
        model: &mut Model<'_>,
        bound: &mut Ceiling,
        incumbent: &mut Incumbent,
        claimed_rank: Option<Rank>,
        warmup: &mut Warmup,
        per_shift: &mut [usize],
    ) -> Result<()> {
        let mut state = Some(self.opening.fork());
        for (i, &shift) in self.shifts.iter().enumerate() {
            if expired(self.deadline) {
                return Ok(());
            }
            let Some(parent) = state.take() else { break };
            let mut frame = Frame::new(model, parent, &self.pool, shift, self.terminal(i))?;
            let Some(first) = frame.next(&self.pool, self.cap) else {
                break;
            };
            per_shift[i] += 1;
            warmup.first_witness_evaluations += 1;
            state = frame.evaluate(model, first, shift, self.budget)?;
        }
        // 只有一条零动作路径，其余路径的动作数下界为 1，平分时也适用。
        let mut upper = bound.rank;
        upper.4 = upper.4.min(-1);
        if let Some(complete) = state {
            if complete.changes == 0
                && model
                    .targets(&complete)
                    .iter()
                    .all(|(_, goal, got)| got >= goal)
            {
                let zero = model.rank(&complete, true);
                ensure!(
                    zero <= bound.rank,
                    "zero-action witness contradicts the resource bound"
                );
                upper = upper.max(zero);
            }
            incumbent.consider(model, complete);
        }
        bound.rank = bound.rank.min(upper);
        warmup.zero_action_split = true;
        if let (Some(claim), Some(best)) = (claimed_rank, &incumbent.best) {
            ensure!(
                model.rank(best, true) <= claim,
                "zero-action counterexample to claimed optimal rank"
            );
        }
        Ok(())
    }

    fn guide(
        &self,
        model: &mut Model<'_>,
        bounds: &RootBounds,
        incumbent: &mut Incumbent,
        warmup: &mut Warmup,
        per_shift: &mut [usize],
        allowance: usize,
    ) -> Result<()> {
        let shifts = self.shifts;
        let opening = &self.opening;
        let result = search::run(
            model,
            opening.fork(),
            shifts,
            shifts.last().unwrap().end,
            self.budget,
        );
        let heuristic = result.as_ref().ok().map(|r| &r.best);
        let starting = heuristic
            .into_iter()
            .chain(incumbent.best.as_ref())
            .max_by_key(|node| model.rank(node, true));
        if let Some(starting) = starting {
            let mut hints = guide::Guide::new(
                model,
                opening,
                starting,
                shifts[0],
                allowance / shifts.len(),
                bounds.work().map(|w| &w.speed),
            )?;
            warmup.projections = hints.projections;
            while let Some(child) =
                hints.next(model, opening, &self.pool, shifts, per_shift, None)?
            {
                incumbent.consider(model, child);
            }
            if let Some(best) = &incumbent.best {
                let remaining = allowance.saturating_sub(
                    per_shift.iter().sum::<usize>() - warmup.first_witness_evaluations,
                );
                hints.refine(model, best, remaining / shifts.len())?;
                while let Some(child) =
                    hints.next(model, opening, &self.pool, shifts, per_shift, None)?
                {
                    incumbent.consider(model, child);
                }
            }
        }
        warmup.beam = Some(result);
        Ok(())
    }
}

impl RootBounds {
    fn closed(&self, model: &Model<'_>, incumbent: &Incumbent) -> bool {
        self.ceiling
            .as_ref()
            .zip(incumbent.best.as_ref())
            .is_some_and(|(bound, best)| bound.rank <= model.rank(best, true))
    }
}
