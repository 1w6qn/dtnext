use super::*;

fn changes_state(
    dp: Option<i32>,
    operator_hp: &BTreeMap<String, i32>,
    enemy_hp: &BTreeMap<usize, i32>,
) -> bool {
    dp.is_some() || !operator_hp.is_empty() || !enemy_hp.is_empty()
}

impl Observation {
    pub(crate) fn has_current_correction(&self) -> bool {
        changes_state(self.dp, &self.operator_hp, &self.enemy_hp)
    }

    // Passive samples still need validation, but rotating them out cannot invalidate a suffix.
    fn state_corrections(&self) -> impl DoubleEndedIterator<Item = &Correction> {
        self.history
            .iter()
            .filter(|c| changes_state(c.dp, &c.operator_hp, &c.enemy_hp))
    }

    pub(crate) fn corrections_follow(&self, before: &Self) -> bool {
        let mut history = self.state_corrections();
        if before.has_current_correction() {
            let Some(c) = history.next_back() else {
                return false;
            };
            if c.tick != before.tick
                || c.dp != before.dp
                || c.operator_hp != before.operator_hp
                || c.enemy_hp != before.enemy_hp
            {
                return false;
            }
        }
        history.eq(before.state_corrections())
    }
    fn validate(&self, s: &Stage) -> Result<()> {
        let o = self;
        ensure!(
            o.identity.as_ref().is_none_or(|id| id == &s.identity),
            "observation_identity_mismatch"
        );
        ensure!(
            o.tick <= s.rules.timeout.min(MAX_TIME),
            "observation_out_of_bounds"
        );
        ensure!(
            o.skills.len() <= MAX_ACTIVATIONS
                && o.committed.len() <= s.rules.squad.min(ACTION_CAP)
                && o.disabled.len() <= s.ops.len()
                && o.blocked_tiles.len() <= s.board.tiles.len()
                && o.operator_hp.len() <= s.rules.squad
                && o.enemy_hp.len() <= s.expected,
            "observation_too_large"
        );
        ensure!(o.history.len() <= 1024, "history_too_large");
        ensure!(
            o.history.windows(2).all(|p| p[0].tick < p[1].tick)
                && o.history.last().is_none_or(|c| c.tick < o.tick),
            "history_not_strictly_increasing"
        );
        ensure!(
            o.committed.windows(2).all(|p| p[0].tick < p[1].tick)
                && o.committed.last().is_none_or(|c| c.tick <= o.tick),
            "non_monotonic_action"
        );
        ensure!(
            o.skills.windows(2).all(|p| p[0].tick < p[1].tick)
                && o.skills.last().is_none_or(|c| c.tick <= o.tick),
            "non_monotonic_skill"
        );
        Ok(())
    }
}

impl World {
    pub fn observe(s: &Stage, o: &Observation, b: &Budget) -> Result<Self> {
        o.validate(s)?;
        let mut w = Self {
            tick: 0,
            dp: s.rules.dp,
            lives: s.rules.hp,
            units: Vec::with_capacity(s.rules.squad.min(ACTION_CAP)),
            activations: Vec::new(),
            disabled: vec![false; s.ops.len()],
            blocked: Mask::default(),
            active: Vec::new(),
            wave: 0,
            base: 0,
            cursor: 0,
            events: 0,
            kills: 0,
            spawned: 0,
            leaked: 0,
            deaths: 0,
            first_leak: None,
            leak_resources: None,
            review: None,
            first_death: None,
            trace: 0xcbf2_9ce4_8422_2325,
        };
        let (mut actions, mut skills) = (&o.committed[..], &o.skills[..]);
        for correction in o.state_corrections() {
            let (deployed, activated) = committed_counts(actions, skills, correction.tick);
            let (prefix, tail) = actions.split_at(deployed);
            let (used, rest) = skills.split_at(activated);
            w.run(s, Commands::Fixed(prefix, used), Some(correction.tick), b)?;
            ensure!(
                w.tick == correction.tick && w.ended(s).is_none(),
                "correction_after_battle"
            );
            w.correct(
                s,
                correction.dp,
                &correction.operator_hp,
                &correction.enemy_hp,
                b,
            )?;
            actions = tail;
            skills = rest;
        }
        w.complete_observation(s, o, actions, skills, b)
    }

    /// Incremental prefix validation only: never skip verification of a new
    /// future plan. The caller holds both observations on one immutable stage.
    pub(crate) fn advance_observation(
        &self,
        s: &Stage,
        before: &Observation,
        o: &Observation,
        b: &Budget,
    ) -> Result<Self> {
        if before == o {
            return Ok(self.clone());
        }
        if o.tick <= before.tick
            || !before.disabled.is_empty()
            || !before.blocked_tiles.is_empty()
            || !o.committed.starts_with(&before.committed)
            || !o.skills.starts_with(&before.skills)
            || !o.corrections_follow(before)
        {
            return Self::observe(s, o, b);
        }
        o.validate(s)?;
        let actions = &o.committed[before.committed.len()..];
        let skills = &o.skills[before.skills.len()..];
        if actions.first().is_some_and(|a| a.tick <= before.tick)
            || skills.first().is_some_and(|a| a.tick <= before.tick)
        {
            return Self::observe(s, o, b);
        }
        self.clone().complete_observation(s, o, actions, skills, b)
    }

    fn complete_observation(
        self,
        s: &Stage,
        o: &Observation,
        actions: &[Deploy],
        skills: &[Activation],
        b: &Budget,
    ) -> Result<Self> {
        let mut w = self;
        w.run(s, Commands::Fixed(actions, skills), Some(o.tick), b)?;
        ensure!(
            w.tick == o.tick && w.ended(s).is_none(),
            "observation_after_battle"
        );
        w.correct(s, o.dp, &o.operator_hp, &o.enemy_hp, b)?;
        for id in &o.disabled {
            let idx = s.operator_index(id).context("unknown_disabled_operator")?;
            ensure!(!w.disabled[idx], "duplicate_or_committed_operator");
            w.disabled[idx] = true;
        }
        for &(row, col) in &o.blocked_tiles {
            let cell = s
                .board
                .cell(row, col)
                .context("observation_tile_out_of_bounds")?;
            ensure!(
                !w.blocked.has(cell) && !w.occupied(cell),
                "duplicate_or_occupied_tile"
            );
            w.blocked.add(cell);
        }
        Ok(w)
    }

    fn correct(
        &mut self,
        s: &Stage,
        dp: Option<i32>,
        ally: &BTreeMap<String, i32>,
        foe: &BTreeMap<usize, i32>,
        b: &Budget,
    ) -> Result<()> {
        if let Some(dp) = dp {
            ensure!(
                (0..=s.rules.cap).contains(&dp),
                "observation_dp_out_of_bounds"
            );
            self.dp = dp;
        }
        ensure!(
            ally.len() <= s.rules.squad && foe.len() <= s.expected,
            "correction_too_large"
        );
        for (id, &hp) in ally {
            let u = self
                .units
                .iter_mut()
                .find(|u| s.ops[u.pick.op].member.id == *id && u.hp > 0)
                .context("unknown_active_operator")?;
            ensure!(
                hp > 0 && hp <= s.ops[u.pick.op].hp,
                "operator_hp_out_of_bounds"
            );
            u.hp = hp;
        }
        for (&ordinal, &hp) in foe {
            if b.should_stop() {
                bail!("interrupted")
            }
            let e = self
                .active
                .iter_mut()
                .find(|v| v.spawn.ordinal == ordinal)
                .context("unknown_active_spawn")?;
            ensure!(
                hp > 0 && hp <= s.enemies[e.spawn.enemy].hp,
                "enemy_hp_out_of_bounds"
            );
            e.hp = hp;
        }
        Ok(())
    }
}
