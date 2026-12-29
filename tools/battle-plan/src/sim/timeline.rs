use super::*;

impl World {
    fn wave_event(&self, s: &Stage) -> u32 {
        let Some(w) = s.waves.get(self.wave) else {
            return if self.base > self.tick {
                self.base
            } else {
                NEVER
            };
        };
        if let Some(a) = w.spawns.get(self.cursor) {
            return self.base.saturating_add(a.tick);
        }
        let last = self.base.saturating_add(w.earliest);
        if self
            .active
            .iter()
            .any(|e| e.wave == self.wave && e.spawn.gate)
        {
            w.max_wait.map_or(NEVER, |n| last.saturating_add(n))
        } else {
            last
        }
    }

    pub(super) fn spawn(&mut self, s: &Stage, b: &Budget) -> Result<()> {
        while self.wave < s.waves.len() && self.wave_event(s) <= self.tick {
            if b.should_stop() {
                bail!("interrupted")
            }
            let w = &s.waves[self.wave];
            if let Some(&a) = w.spawns.get(self.cursor) {
                self.cursor += 1;
                self.spawned += 1;
                let mut e = Target {
                    spawn: a,
                    wave: self.wave,
                    base: self.base,
                    node: 0,
                    hp: s.enemies[a.enemy].hp,
                    ready: self.tick,
                    movement: self.tick,
                    blocked: None,
                    regen_remainder: 0,
                };
                e.movement = e.next(s, self.tick);
                self.active.push(e);
            } else {
                self.wave += 1;
                self.cursor = 0;
                self.base = self.tick.saturating_add(w.post);
            }
        }
        Ok(())
    }

    fn next_time(&self, s: &Stage) -> u32 {
        let mut t = self.wave_event(s).min(s.rules.timeout).min(MAX_TIME);
        if self.activations.last().is_some_and(|a| a.tick == self.tick) {
            t = t.min(self.tick + 1)
        }
        for u in &self.units {
            if u.hp == 0 {
                continue;
            }
            t = t.min(u.income);
            if u.skill_ready > self.tick {
                t = t.min(u.skill_ready)
            }
            if u.ready > self.tick {
                t = t.min(u.ready)
            }
        }
        for e in &self.active {
            if e.blocked.is_none() {
                t = t.min(e.movement)
            }
            if e.ready > self.tick {
                t = t.min(e.ready)
            }
            if s.enemies[e.spawn.enemy].regeneration != 0 {
                t = t.min((self.tick / FPS + 1) * FPS)
            }
        }
        t.max(self.tick.saturating_add(1))
    }

    fn advance(&mut self, s: &Stage, t: u32, b: &Budget) -> Result<()> {
        let delta = t - self.tick;
        let gains = t / s.rules.interval - self.tick / s.rules.interval;
        if delta>1 && let Some(log)=&mut self.review {
            // Between scheduled events there is only passive income. Sampling
            // these instants must not introduce additional combat turns.
            for (&sample,amount) in log.dp.range_mut((self.tick+1)..t) {
                let gains = sample / s.rules.interval - self.tick / s.rules.interval;
                *amount = Some(self.dp.saturating_add(gains as i32).min(s.rules.cap));
            }
        }
        self.tick = t;
        self.grant(s, gains as i32);
        for u in &mut self.units {
            if u.hp == 0 || u.income > t {
                continue;
            }
            if let Some(i) = &s.ops[u.pick.op].income {
                self.dp = (self.dp + i.amount).min(s.rules.cap);
                u.income = t.saturating_add(i.every);
            }
        }
        if let Some(amount)=self.review.as_mut().and_then(|log|log.dp.get_mut(&t)) {
            *amount=Some(self.dp);
        }
        for (i, e) in self.active.iter_mut().enumerate() {
            if i != 0 && i & 127 == 0 && b.should_stop() {
                bail!("interrupted")
            }
            let def = &s.enemies[e.spawn.enemy];
            if def.regeneration != 0 {
                let value = e.regen_remainder + i64::from(def.regeneration) * i64::from(delta);
                e.hp =
                    (i64::from(e.hp) + value / i64::from(FPS)).clamp(0, i64::from(def.hp)) as i32;
                e.regen_remainder = if e.hp == def.hp && value > 0 {
                    0
                } else {
                    value % i64::from(FPS)
                };
            }
            if e.blocked.is_some() {
                e.movement = e.movement.saturating_add(delta)
            }
        }
        self.spawn(s, b)?;
        for e in &mut self.active {
            if e.blocked.is_some() || e.hp <= 0 {
                continue;
            }
            let track = &s.tracks[e.spawn.track];
            while e.movement <= t && e.node + 1 < track.nodes.len() {
                e.node += 1;
                e.movement = e.next(s, t);
            }
            if e.node + 1 == track.nodes.len() {
                self.leaked += 1;
                self.lives = self.lives.saturating_sub(s.enemies[e.spawn.enemy].life);
                self.leak_resources.get_or_insert((
                    self.dp,
                    s.rules.limit.saturating_sub(self.units.len() - self.deaths),
                    e.cell(s),
                ));
                self.first_leak.get_or_insert(Incident {
                    tick: t,
                    index: e.spawn.ordinal,
                    hp: e.hp,
                });
                e.hp = -1;
            }
        }
        self.active.retain(|e| e.hp >= 0);
        Ok(())
    }

    pub(super) fn block(&mut self, s: &Stage) {
        for e in &mut self.active {
            if e.blocked.is_some() || s.tracks[e.spawn.track].air || e.hp <= 0 {
                continue;
            }
            let cell = e.cell(s);
            let n = s.enemies[e.spawn.enemy].block;
            if cell == HIDDEN {
                continue;
            }
            if let Some((j, u)) = self.units.iter_mut().enumerate().find(|(_, u)| {
                u.hp > 0
                    && u.pick.cell == cell
                    && s.ops[u.pick.op].block >= s.enemies[e.spawn.enemy].required_block
                    && s.ops[u.pick.op].block.saturating_sub(u.used) >= n
            }) {
                u.used += n;
                e.blocked = Some(j);
            }
        }
    }

    fn stamp(&mut self, s: &Stage) {
        let mut h = self.trace;
        let mut push = |value: u64| h = (h ^ value).wrapping_mul(0x100_0000_01b3);
        push(self.tick as u64);
        push(self.dp as u64);
        push(self.lives as u64);
        push(self.activations.len() as u64);
        push(self.kills as u64);
        push(self.leaked as u64);
        push(self.wave as u64);
        for u in &self.units {
            push(((u.pick.op as u64) << 48) | ((u.pick.cell as u64) << 32) | u.hp as u64);
        }
        for e in &self.active {
            push(((e.spawn.ordinal as u64) << 48) | ((e.cell(s) as u64) << 32) | e.hp as u64);
        }
        self.trace = h;
    }

    pub(super) fn run(
        &mut self,
        s: &Stage,
        commands: Commands<'_>,
        until: Option<u32>,
        b: &Budget,
    ) -> Result<Option<Outcome>> {
        let mut i = 0;
        let mut j = 0;
        let remaining =
            |i: usize, j: usize| matches!(&commands,Commands::Fixed(a,k) if i<a.len()||j<k.len());
        loop {
            if b.should_stop() {
                bail!("interrupted")
            }
            let mut t = if self.events == 0 {
                0
            } else {
                self.next_time(s)
            };
            // A passive read between events advances the continuous clock
            // (income, blocked movement, regeneration) but is not an extra
            // combat turn. No ad-hoc attacks/heals, event count or trace.
            if let Some(end) = until
                && end < t
                && !remaining(i, j)
            {
                self.advance(s, end, b)?;
                return Ok(None);
            }
            if let Some(end) = until {
                t = t.min(end)
            }
            let command = match commands {
                Commands::Draft(picks) => picks.get(i).map(|&p| (p, self.affordable(s, p))),
                Commands::Fixed(actions, skills) => {
                    if let Some(a) = skills.get(j) {
                        ensure!(
                            a.tick > self.tick && a.tick <= MAX_TIME,
                            "non_monotonic_skill"
                        );
                        t = t.min(a.tick)
                    }
                    if let Some(a) = actions.get(i) {
                        ensure!(
                            a.tick > self.tick && a.tick <= MAX_TIME,
                            "non_monotonic_action"
                        );
                        if a.tick <= t {
                            Some((Pick::decode(a, s)?, a.tick))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
            };
            if let Some((_, at)) = command {
                t = t.min(at)
            }
            self.advance(s, t, b)?;
            let deploying = command.is_some_and(|c| c.1 == t);
            if let Some((p, at)) = command
                && at == t
            {
                self.deploy(s, p)?;
                i += 1;
            }
            self.block(s);
            match commands {
                Commands::Draft(_) if !deploying => self.activate(s)?,
                Commands::Fixed(_, skills) => {
                    if let Some(a) = skills.get(j)
                        && a.tick == t
                    {
                        ensure!(!deploying, "conflicting_actions");
                        let k = self
                            .units
                            .iter()
                            .position(|u| s.ops[u.pick.op].member.id == a.operator)
                            .context("skill_operator_not_deployed")?;
                        self.use_skill(s, k)?;
                        j += 1;
                    }
                }
                _ => {}
            }
            self.attack(s, b)?;
            self.retaliation(s, b)?;
            self.events += 1;
            self.stamp(s);
            if let Some(end) = self.ended(s) {
                ensure!(!remaining(i, j), "unplayed_action");
                return Ok(Some(self.outcome(s, end)));
            }
            if until == Some(t) {
                ensure!(!remaining(i, j), "committed_action_after_observation");
                return Ok(None);
            }
            if self.events >= MAX_EVENTS {
                ensure!(!remaining(i, j), "event_limit");
                return Ok(Some(self.outcome(s, End::Stalled)));
            }
        }
    }
}
