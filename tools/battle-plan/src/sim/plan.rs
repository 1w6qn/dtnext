use super::*;

pub(crate) fn committed_counts(
    actions: &[Deploy],
    skills: &[Activation],
    tick: u32,
) -> (usize, usize) {
    (
        actions.partition_point(|action| action.tick <= tick),
        skills.partition_point(|skill| skill.tick <= tick),
    )
}

impl Plan {
    pub(crate) fn deployments(&self) -> impl Iterator<Item = &Deploy> {
        self.observation.committed.iter().chain(&self.actions)
    }

    pub(crate) fn activations(&self) -> impl Iterator<Item = &Activation> {
        self.observation.skills.iter().chain(&self.skills)
    }

    pub fn create(
        s: &Stage,
        obs: &Observation,
        actions: Vec<Deploy>,
        skills: Vec<Activation>,
        outcome: Outcome,
    ) -> Result<Self> {
        let assessment = frames::Assessment::for_plan(s, obs, &actions, &outcome);
        let mut p = Self {
            identity: s.identity.clone(),
            observation: obs.clone(),
            actions,
            skills,
            outcome,
            assessment,
            fingerprint: String::new(),
        };
        p.fingerprint = p.digest()?;
        Ok(p)
    }
    fn digest(&self) -> Result<String> {
        Ok(sha256(&serde_json::to_vec(&(
            &self.identity,
            &self.observation,
            &self.actions,
            &self.skills,
            &self.outcome,
            &self.assessment,
        ))?))
    }
    /// Turn a verified suffix into a new prefix. Prior state corrections stay
    /// at their original ticks; moving a correction forward changes the battle.
    pub fn checkpoint(&self, s: &Stage, tick: u32, b: &Budget) -> Result<Observation> {
        self.check(s, b)?;
        let mut next = self.observation.clone();
        next.identity = Some(self.identity.clone());
        ensure!(
            tick >= next.tick && tick < self.outcome.tick,
            "checkpoint_outside_live_interval"
        );
        if tick == next.tick {
            return Ok(next);
        }
        if next.has_current_correction() {
            next.history.push(Correction {
                tick: next.tick,
                dp: next.dp.take(),
                operator_hp: std::mem::take(&mut next.operator_hp),
                enemy_hp: std::mem::take(&mut next.enemy_hp),
            });
        }
        let (actions, skills) = committed_counts(&self.actions, &self.skills, tick);
        next.committed.extend_from_slice(&self.actions[..actions]);
        next.skills.extend_from_slice(&self.skills[..skills]);
        next.tick = tick;
        World::observe(s, &next, b)?;
        Ok(next)
    }
    pub(crate) fn replay_perfect(
        self,
        s: &Stage,
        mut world: World,
        b: &Budget,
    ) -> Result<Option<Self>> {
        let Ok(outcome) = world.replay(s, &self.actions, &self.skills, b) else {
            return Ok(None);
        };
        if outcome.end != End::Perfect {
            return Ok(None);
        }
        Self::create(s, &self.observation, self.actions, self.skills, outcome).map(Some)
    }
    pub fn check(&self, s: &Stage, b: &Budget) -> Result<()> {
        self.check_from(s, None, b)
    }
    /// A job may reuse its validated prefix. Always replay the entire proposed suffix.
    pub(crate) fn check_from(
        &self,
        s: &Stage,
        prefix: Option<(&Observation, &World)>,
        b: &Budget,
    ) -> Result<()> {
        ensure!(
            prefix.is_none_or(|(obs, _)| &self.observation == obs) && self.identity == s.identity,
            "plan_identity_mismatch"
        );
        ensure!(
            self.fingerprint == self.digest()?,
            "plan_fingerprint_mismatch"
        );
        let mut w = match prefix {
            Some((_, world)) => world.clone(),
            None => World::observe(s, &self.observation, b)?,
        };
        let outcome = w.replay(s, &self.actions, &self.skills, b)?;
        ensure!(self.outcome == outcome, "replay_outcome_mismatch");
        ensure!(
            self.assessment
                == frames::Assessment::for_plan(s, &self.observation, &self.actions, &outcome),
            "replay_assessment_mismatch"
        );
        Ok(())
    }
}
