use super::*;

impl ProofPlan<'_> {
    pub(super) fn replay_witness(
        &self,
        model: &mut Model<'_>,
        bounds: &mut RootBounds,
        incumbent: &mut Incumbent,
    ) -> Result<Witness> {
        let mut shared_seed_replay = false;
        if let Some(report) = &self.request.verification {
            incumbent.best = Some(report.verify_witness(
                model,
                &self.opening,
                &self.pool,
                self.shifts,
                self.budget,
                self.cap,
                &self.request.binding,
                self.deadline,
            )?);
        } else if let Some(report) = &self.request.seed {
            let (node, reused) = self.replay_seed(model, report)?;
            incumbent.best = Some(node);
            shared_seed_replay = reused;
        }
        if let Some(report) = &self.request.candidate {
            let node = report.replay_candidate(
                model,
                &self.opening,
                &self.pool,
                self.shifts,
                self.budget,
                self.cap,
                self.deadline,
            )?;
            incumbent.consider(model, node);
        }
        let seed_seat_stats = self.refine_seats(model, bounds, incumbent)?;
        let opening_rank = incumbent.best.as_ref().map(|best| model.rank(best, true));
        let scoped_reference = (self.scoped() && self.request.seed.is_some())
            .then_some(opening_rank)
            .flatten();
        let claimed_rank = if self.checking() { opening_rank } else { None };
        ensure!(
            !opening_rank
                .zip(bounds.ceiling.as_ref().map(|bound| bound.rank))
                .is_some_and(|(claim, bound)| claim > bound),
            "verified feasible witness contradicts the model upper bound"
        );
        let preparation = self.request.preparation.as_deref();
        let checked_reference_bounds = scoped_reference.is_some()
            && preparation.is_some_and(|prep| {
                prep.replayed_seed
                    .borrow()
                    .as_ref()
                    .is_some_and(|frozen| frozen.checked_bounds)
            });
        let mut completed_reference_audit = checked_reference_bounds;
        if let Some((env, best)) = bounds
            .envelope
            .as_deref()
            .zip(incumbent.best.as_ref())
            .filter(|_| !checked_reference_bounds)
        {
            let fully_checked = self.audit(model, bounds, env, best)?;
            if scoped_reference.is_some() && fully_checked {
                completed_reference_audit = true;
                if let Some(prep) = preparation {
                    if let Some(frozen) = prep.replayed_seed.borrow_mut().as_mut() {
                        frozen.checked_bounds = true;
                    }
                }
            }
        }
        if let Some(reference) = scoped_reference.filter(|_| completed_reference_audit) {
            self.compare_work(model, bounds, reference);
        }
        Ok(Witness {
            claimed_rank,
            scoped_reference,
            shared_seed_replay,
            seed_seat_stats,
        })
    }

    fn replay_seed(&self, model: &mut Model<'_>, report: &ReportInput) -> Result<(Node, bool)> {
        let shared = self.request.preparation.as_deref();
        let key = shared.map(|_| report.seed_cache_key()).transpose()?;
        if let Some((shared, key)) = shared.zip(key.as_ref()) {
            if let Some(frozen) = shared.replayed_seed.borrow().as_ref() {
                ensure!(
                    frozen.binding == self.request.binding && &frozen.key == key,
                    "scoped proof reference differs from the prepared binding or certificate"
                );
                let node = frozen.node.fork();
                if let Some(choice) = node.witness.choices().last() {
                    model.delivery_floor = choice.delivery_floor;
                }
                return Ok((node, true));
            }
        }
        let node = report.replay_seed(
            model,
            &self.opening,
            &self.pool,
            self.shifts,
            self.budget,
            self.cap,
            &self.request.binding,
            self.deadline,
        )?;
        if let Some((shared, key)) = shared.zip(key) {
            *shared.replayed_seed.borrow_mut() = Some(ScopedSeedCache {
                binding: self.request.binding.clone(),
                key,
                node: node.fork(),
                checked_bounds: false,
            });
        }
        Ok((node, false))
    }

    fn refine_seats(
        &self,
        model: &mut Model<'_>,
        bounds: &RootBounds,
        incumbent: &mut Incumbent,
    ) -> Result<Option<SeedSeatStats>> {
        let refine_seed_seats = &self.request.refine_seed_seats;
        if refine_seed_seats.is_empty() {
            return Ok(None);
        }
        ensure!(
            !self.request.unpruned
                && !self.checking()
                && !self.resumed()
                && !self.scoped()
                && self.journal.is_none(),
            "seed refinement is separate from scoped, resumed and unpruned proof"
        );
        let selected = incumbent
            .best
            .take()
            .ok_or_else(|| anyhow::anyhow!("seed refinement needs a verified feasible witness"))?;
        let first = refine_seed_seats
            .iter()
            .filter(|s| s.starts_with("1/"))
            .count();
        ensure!(
            first == 0 || first == refine_seed_seats.len(),
            "choose either first-visit or last-visit refinement"
        );
        let refined = if first != 0 {
            seed_seat::first_seats(
                model,
                &self.opening,
                selected,
                self.shifts,
                &self.pool,
                refine_seed_seats,
                self.deadline,
                bounds.envelope.as_deref(),
            )?
        } else {
            seed_seat::last_seats(
                model,
                &self.opening,
                selected,
                self.shifts,
                &self.pool,
                refine_seed_seats,
                self.deadline,
            )?
        };
        incumbent.best = Some(refined.node);
        Ok(Some(SeedSeatStats {
            evaluated: refined.evaluated,
            terminal_alternatives_evaluated: refined.terminal_alternatives_evaluated,
            improved_seats: refined.improved_seats,
            all_requested_seats_checked: refined.all_requested_seats_checked,
        }))
    }
}
