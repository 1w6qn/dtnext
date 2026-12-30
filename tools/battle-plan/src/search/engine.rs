use super::draft::Draft;
use super::*;

// Refilling an unchanged prefix can waste DP on a late deployment.
fn continuation(old: &Plan, job: &Job) -> Option<Plan> {
    let before = &old.observation;
    let now = &job.obs;
    if old.outcome.end != End::Perfect
        || now.tick < before.tick
        || now.tick >= old.outcome.tick
        || now.disabled != before.disabled
        || now.blocked_tiles != before.blocked_tiles
        || now.has_current_correction()
        || !now.corrections_follow(before)
    {
        return None;
    }
    let (committed_actions, committed_skills) =
        committed_counts(&old.actions, &old.skills, now.tick);
    if !now.committed.iter().eq(before
        .committed
        .iter()
        .chain(&old.actions[..committed_actions]))
        || !now
            .skills
            .iter()
            .eq(before.skills.iter().chain(&old.skills[..committed_skills]))
    {
        return None;
    }
    Plan::create(
        &job.prep.stage,
        now,
        old.actions[committed_actions..].to_vec(),
        old.skills[committed_skills..].to_vec(),
        old.outcome.clone(),
    )
    .ok()
}

impl Engine {
    pub fn attempts(&self) -> u32 {
        self.attempt
    }
    pub fn build(job: Job, prior: Option<&Plan>, revision: u64) -> Self {
        let s = &job.prep.stage;
        let mut hint = Vec::new();
        let mut prior_candidate = None;
        let mut seed = job.opts.seed;
        if let Some(old) = prior
            && old.identity == s.identity
        {
            if old.observation == job.obs
                && (old.outcome.end == End::Perfect || job.opts.attempts > 1)
            {
                prior_candidate = Some(old.clone())
            } else {
                prior_candidate = continuation(old, &job);
            }
            if old.outcome.end != End::Perfect && revision != 0 {
                // Different repeated short windows should explore different
                // branches. Static solves remain a pure function of the seed.
                seed ^= Rng(revision).next();
            }
            hint = prior_candidate
                .as_ref()
                .unwrap_or(old)
                .actions
                .iter()
                .filter(|a| !job.obs.committed.contains(a))
                .filter_map(|a| Pick::decode(a, s).ok())
                .collect();
        }
        Self {
            job,
            advice: repair::Advice::default(),
            epoch_best: None,
            rng: Rng(seed),
            root_seed: seed,
            attempt: 0,
            seen: HashSet::new(),
            hint,
            elite: Vec::new(),
            focus: None,
            verified_best: std::cell::Cell::new(None),
            prior_candidate,
            last_error: None,
            effective: 0,
        }
    }
    fn propose(&mut self, b: &Budget) -> Vec<Pick> {
        let mut d = Draft::start(&self.job.prep, &self.job.world);
        let attempt = self.attempt % ATTEMPTS_PER_EPOCH;
        if self.attempt == 0 && !self.hint.is_empty() {
            d.seed(&self.hint);
            if d.picks.len() == self.hint.len() {
                return d.picks;
            }
        }
        if attempt >= 8
            && matches!(attempt % 8, 0 | 5)
            && let Some(f) = &self.focus
            && let Some(order) = self
                .advice
                .variant(&self.job, &self.elite, f, &mut self.rng, b)
        {
            return order;
        }
        if attempt >= 2 && !self.elite.is_empty() && attempt % 3 != 0 {
            let mut carry = self.elite.clone();
            let deployed = self
                .effective
                .max(1)
                .min(self.job.world.slots(&self.job.prep.stage).max(1))
                .min(carry.len());
            let pivot = self.rng.next() as usize % deployed;
            match attempt % 9 {
                1 => {
                    let other = self.rng.next() as usize % deployed;
                    carry.swap(pivot, other);
                    d.seed(&carry)
                }
                2 => {
                    carry.remove(pivot);
                    d.seed(&carry)
                }
                4 | 5 | 7 => {
                    // Preserve later healers and blockers when replacing one deployment.
                    let old = carry.remove(pivot);
                    d.seed(&carry);
                    let occupied = d.picks.len();
                    if attempt % 9 == 4 {
                        d.used[old.op] = true
                    } else if attempt % 9 == 5 {
                        d.blocked.add(old.cell)
                    }
                    if d.choose(attempt, self.focus.as_ref(), &mut self.rng, b)
                        && d.picks.len() > occupied
                    {
                        let correction = d.picks.pop().unwrap();
                        d.picks.insert(pivot.min(occupied), correction);
                    }
                }
                _ => d.seed(&carry[..pivot]),
            }
        }
        let focus = if attempt % 3 == 0 {
            None
        } else {
            self.focus.as_ref()
        };
        // Counterexample rounds need a different opener even if the default cleared one branch.
        let profile = if attempt == 0 && (self.job.opts.seed != 0 || self.attempt > 0) {
            (self.rng.next() as u32).max(1)
        } else {
            attempt
        };
        while d.picks.len() < d.target && d.choose(profile, focus, &mut self.rng, b) {}
        d.picks
    }
    fn tactics(&mut self) -> Tactics {
        let delay = |n: u64| [0, 1, FPS / 3, FPS / 2, FPS, 2 * FPS][n as usize % 6];
        let r = self.rng.next();
        Tactics {
            deploy_gap: delay(r),
            skill_delay: delay(r >> 8),
            extra_targets: ((r >> 16) % 3) as u8,
            stop_when_idle: (r >> 20) & 1 == 1,
        }
    }
    fn candidate(
        &mut self,
        order: Vec<Pick>,
        tactics: Tactics,
        b: &Budget,
    ) -> Result<Option<Plan>> {
        let s = &self.job.prep.stage;
        let mut w = self.job.world.clone();
        let outcome = w.try_tactics(s, &order, tactics, b)?;
        let mut rank = outcome.rank();
        if !crate::sim::frames::Assessment::new(s, &w).gaps.is_empty() {
            rank.0 = Quality::Partial;
        }
        let improves = self.verified_best.get().is_none_or(|best| rank > best);
        let epoch = (self.attempt - 1) / ATTEMPTS_PER_EPOCH;
        let objective = local_objective(&outcome, epoch, rank);
        if (epoch == 0 && improves)
            || (epoch > 0 && self.epoch_best.is_none_or(|old| objective > old))
        {
            self.epoch_best = Some(objective);
            self.effective = w.units[self.job.world.units.len()..]
                .iter()
                .take_while(|u| outcome.first_leak.is_none_or(|l| u.deployed <= l.tick))
                .count();
            self.focus = Focus::new(s, &outcome);
            self.advice =
                repair::Advice::capture(s, &self.job.world, &w, self.focus.as_ref(), &outcome);
            self.elite = order;
        }
        if !improves {
            return Ok(None);
        }
        let actions = w.units[self.job.world.units.len()..]
            .iter()
            .map(|u| u.pick.encode(u.deployed, s))
            .collect();
        let skills = w.activations[self.job.world.activations.len()..].to_vec();
        let plan = Plan::create(s, &self.job.obs, actions, skills, outcome)?;
        Ok(Some(plan))
    }
}

impl Search for Engine {
    type Plan = Plan;
    type Score = i64;
    fn step(&mut self, b: &Budget) -> Step<Plan> {
        if self.attempt >= self.job.opts.attempts || b.should_stop() {
            return Step::Exhausted;
        }
        if let Some(plan) = self.prior_candidate.take() {
            self.attempt += 1;
            self.effective = self.hint.len();
            self.elite = std::mem::take(&mut self.hint);
            self.focus = Focus::new(&self.job.prep.stage, &plan.outcome);
            return Step::Candidate(plan);
        }
        if self.attempt > 0 && self.attempt.is_multiple_of(ATTEMPTS_PER_EPOCH) {
            self.advice = repair::Advice::default();
            self.epoch_best = None;
            self.elite.clear();
            self.focus = None;
            self.effective = 0;
            self.rng = Rng(self
                .root_seed
                .wrapping_add(u64::from(self.attempt / ATTEMPTS_PER_EPOCH)));
            if self.seen.len() >= SEEN_ORDER_LIMIT {
                self.seen.clear()
            }
        }
        let retime = self.attempt % 5 == 3 && !self.elite.is_empty();
        let order = if retime {
            self.elite.clone()
        } else {
            self.propose(b)
        };
        self.attempt += 1;
        let mut tactics = Tactics::default();
        if retime || self.seen.contains(&(order.clone(), tactics)) {
            tactics = self.tactics();
        }
        if b.should_stop() || !self.seen.insert((order.clone(), tactics)) {
            return Step::Pending;
        }
        match self.candidate(order, tactics, b) {
            Ok(Some(p)) => Step::Candidate(p),
            Ok(None) => Step::Pending,
            Err(err) => {
                if !b.should_stop() {
                    self.last_error = Some(err.to_string())
                }
                Step::Pending
            }
        }
    }
    fn verify(&self, p: &Plan, b: &Budget) -> Verdict<i64> {
        let prefix = (&self.job.obs, &self.job.world);
        if p.check_from(&self.job.prep.stage, Some(prefix), b).is_err() {
            return Verdict::Reject;
        }
        let (mut quality, score) = p.outcome.rank();
        if !p.assessment.gaps.is_empty() {
            quality = Quality::Partial;
        }
        if self
            .verified_best
            .get()
            .is_none_or(|old| (quality, score) > old)
        {
            self.verified_best.set(Some((quality, score)));
        }
        match quality {
            Quality::Perfect => Verdict::Perfect(score),
            Quality::Complete => Verdict::Complete(score),
            Quality::Partial => Verdict::Partial(score),
        }
    }
}
