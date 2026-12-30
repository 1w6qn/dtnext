use super::*;
use frames::Flag;

#[derive(Default, Clone)]
pub(super) struct Cursor {
    pub actions: usize,
    pub skills: usize,
}

impl Cursor {
    pub fn remaining(&self, commands: Commands<'_>) -> bool {
        match commands {
            Commands::Draft(..) => false,
            Commands::Fixed(a, k) => self.actions < a.len() || self.skills < k.len(),
            Commands::Ordered(a) => self.actions < a.len(),
        }
    }
}

impl World {
    pub(super) fn spawn(&mut self, s: &Stage, b: &Budget) -> Result<()> {
        while let Some(w) = s.waves.get(self.wave) {
            if b.should_stop() {
                bail!("interrupted")
            }
            use crate::stage::Assignment;
            let offset = self.base.saturating_add(self.fragment_delay);
            let next = w.spawns.get(self.cursor);
            if let Some(cue) = w.cues.get(self.cue_cursor).filter(|cue| {
                next.is_none_or(|a| {
                    cue.fragment < a.fragment_index
                        || cue.fragment == a.fragment_index
                            && !matches!(cue.assignment, Assignment::WaitFragment { .. })
                            && cue.tick <= a.tick
                })
            }) {
                let due = offset.saturating_add(cue.tick);
                if due > self.tick {
                    break;
                }
                if matches!(cue.assignment, Assignment::WaitFragment { .. })
                    && self.active.iter().any(|e| {
                        e.wave == self.wave
                            && e.spawn.fragment_index == cue.fragment
                            && e.spawn.block_fragment
                    })
                {
                    break;
                }

                if matches!(cue.assignment, Assignment::WaitFragment { base: true }) {
                    self.triggered.add(Flag::WaitBase);
                    let Some(placed) = s.sandbox.as_ref().and_then(|n| n.base_placed_tick) else {
                        self.missing_base = true;
                        record!(self.journal,"kind":"awaiting_input","field":"sandbox_battle.base_placed_tick");
                        break;
                    };
                    if self.tick < placed {
                        break;
                    }
                }
                self.cue_cursor += 1;
                match cue.assignment {
                    Assignment::WaitFragment { base } => {
                        let delay = self.tick - due;
                        self.fragment_delay = self.fragment_delay.saturating_add(delay);
                        self.triggered.add(Flag::WaitFragment);
                        record!(self.journal,"kind":"fragment_release","base":base,"wave":self.wave,"fragment":cue.fragment,"due":due,"delay":delay);
                    }
                    Assignment::BattleEvent { action } => {
                        let key = w.actions[action].script_key.as_deref();
                        let modeled = key == Some("WaitBase") && s.sandbox.is_some();
                        record!(self.journal,"kind":"battle_event","key":key,"modeled":modeled);
                    }
                    Assignment::Obstacle { action, active } => {
                        let key = w.actions[action]
                            .script_key
                            .as_deref()
                            .context("unnamed_obstacle_action")?;
                        self.scripted_obstacle(s, b, key, active)?;
                    }
                    Assignment::Unlock { op } => {
                        if self.locked_cards.remove(&op) {
                            self.triggered.add(Flag::Unlock);
                            record!(self.journal,"kind":"card_unlocked","key":s.ops[op].member.id);
                        }
                    }
                    Assignment::Place { op, cell, dir } => {
                        self.triggered.add(Flag::ScriptedDeploy);
                        self.enter_operator(s, Pick { op, cell, dir }, 0, true)?;
                    }
                    Assignment::Hangar { cell, active } => {
                        self.set_hangar(s, cell, active);
                    }
                    Assignment::Withdraw { op, cell } => {
                        if let Some(index) = self.units.iter().rposition(|u| {
                            u.preplaced && u.pick.op == op && u.pick.cell == cell && u.hp > 0
                        }) {
                            self.triggered.add(Flag::ScriptedWithdraw);
                            record!(self.journal,"kind":"withdraw","unit":format!("a:{index}"),"refund":0);
                            self.remove_operator(s, index);
                        }
                    }
                }
                continue;
            }
            if let Some(mut a) = next.copied() {
                if offset.saturating_add(a.tick) > self.tick {
                    break;
                }
                a.fragment = a.fragment.saturating_add(self.fragment_delay);
                self.cursor += 1;
                self.spawned += 1;
                if s.enemies[a.enemy].not_count {
                    self.triggered.add(Flag::OptionalTarget);
                }
                if !a.gate {
                    self.triggered.add(Flag::NoWaveGate);
                }
                let track = &s.tracks[a.track];
                match track.end {
                    TrackEnd::Patrol { .. } => self.triggered.add(Flag::Patrol),
                    TrackEnd::Hold => self.triggered.add(Flag::Stationary),
                    TrackEnd::Exit => {}
                }
                if !s.enemies[a.enemy].untargetable && !s.enemies[a.enemy].civilian() {
                    self.triggered.add(
                        if s.enemies[a.enemy]
                            .motion
                            .is_some_and(|m| m.hitbox.is_some())
                        {
                            Flag::CircleHitbox
                        } else {
                            Flag::MissingHitbox
                        },
                    );
                }
                let offset = self.rng.scatter(a.ordinal, track.random_range);
                if s.map_seed.is_some() {
                    self.triggered.add(Flag::MapRandom);
                }
                if track.random_range != Point::default() {
                    self.triggered.add(Flag::Scatter);
                }
                let mut e = target(
                    s,
                    a,
                    self.wave,
                    self.base,
                    self.tick,
                    offset,
                    self.units.len(),
                );
                e.detour = self.spawn_detour(a.track);
                if e.detour.is_some() {
                    e.movement = e.next(s, e.ready);
                }
                if let (Some(clock), Some(rule)) = (self.danger, &s.rules.environment.danger) {
                    e.danger_level(s, rule, clock.level)?;
                }
                self.triggered.add(Flag::Spawn);
                if e.pending_born.is_some() {
                    self.triggered.add(Flag::BornDelay);
                }
                if s.enemies[a.enemy].civilian() {
                    self.triggered.add(Flag::Civilian);
                }
                if s.enemies[a.enemy].motion.is_some_and(|m| m.start.is_some()) {
                    self.triggered.add(Flag::EnemyEntry);
                }
                if s.enemies[a.enemy].untargetable {
                    self.triggered.add(Flag::Untargetable);
                }
                if s.enemies[a.enemy].immune_damage {
                    self.triggered.add(Flag::Invincible);
                }
                let def = &s.enemies[a.enemy];
                if def.rooted {
                    self.triggered.add(Flag::Bound);
                }
                if !def.can_exit {
                    self.triggered.add(Flag::NoExit);
                }
                if def.immortal {
                    self.triggered.add(Flag::Immortal);
                }
                if def.one_per_hit {
                    self.triggered.add(Flag::HitsOnly);
                }
                if def.abilities.invisible {
                    self.triggered.add(Flag::Invisible);
                }
                if s.enemies[a.enemy].abilities.refraction != 0 {
                    self.triggered.add(Flag::Refraction);
                }
                if s.tracks[a.track].air {
                    self.triggered.add(Flag::EnemyAir);
                }
                if s.enemies[a.enemy].unblockable {
                    self.triggered.add(Flag::EnemyUnblockable);
                }
                record!(self.journal, "kind":"spawn", "unit":format!("e:{}",a.ordinal), "key":s.enemies[a.enemy].id, "wave": self.wave, "track":a.track);
                self.active.push(e);
            } else {
                let last = offset.saturating_add(w.earliest);
                if self.tick < last
                    || w.max_wait
                        .is_none_or(|n| self.tick < last.saturating_add(n))
                        && self.active.iter().any(|e| {
                            e.wave == self.wave
                                && e.spawn.gate
                                && (self.wave + 1 < s.waves.len() || e.required(s))
                        })
                {
                    break;
                }
                self.wave += 1;
                self.fragment_delay = 0;
                self.cursor = 0;
                self.cue_cursor = 0;
                self.base = self.tick.saturating_add(w.post);
            }
        }
        Ok(())
    }

    fn advance(&mut self, s: &Stage, t: u32, b: &Budget) -> Result<()> {
        let delta = t - self.tick;
        let gains = t / s.rules.interval - self.tick / s.rules.interval;
        self.tick = t;
        self.danger_tick(s, delta)?;
        self.advance_reinforcements(s)?;
        if gains > 0 && self.dp < self.dp_cap {
            record!(self.journal, "kind":"passive_dp","amount":gains);
        }
        self.grant(gains as i32);
        self.resolve_explosions(s)?;
        self.doll_tick(s)?;
        self.pollution_tick(s);
        self.skill_cycles(s);
        self.healing_tick(s);
        if t == 0 {
            if !self.barriers.is_empty() {
                self.triggered.add(Flag::Barrier);
            }
            for &p in &s.predeployed {
                self.enter_operator(s, p, 0, true)?;
            }
        }
        for (index, u) in self.units.iter_mut().enumerate() {
            if u.hp == 0 || u.switching() {
                continue;
            }
            if !u.slows.is_empty() {
                let count = u.slows.len();
                u.slows.retain(|(until, _)| *until > t);
                if count != u.slows.len() {
                    record!(self.journal,"kind":"attack_speed_modifier_end","unit":format!("a:{index}"));
                }
            }
            if t > u.deployed {
                if let Some(rate) = s.ops[u.pick.op].traits.geek_loss
                    && health::periodic(t - u.deployed, 1.)
                {
                    let before = u.hp;
                    u.hp = before
                        .loss(Hp::from(u.max_hp).scaled(rate))
                        .max(Hp::from(1));
                    self.triggered.add(Flag::GeekLoss);
                    record!(self.journal,"kind":"geek_loss","unit":format!("a:{index}"),"amount":before-u.hp,"hp":u.hp);
                }
                let points = u.regeneration.advance();
                if points > 0 && u.hp < u.max_hp {
                    self.triggered.add(Flag::OperatorRegen);
                    let before = u.hp;
                    u.hp = u.hp.heal(points, u.max_hp);
                    let delta = u.hp - before;
                    record!(self.journal,"kind":"regeneration","unit":format!("a:{index}"),"delta":delta);
                }
            }
            if u.income > t {
                continue;
            }
            if let Some(i) = &s.ops[u.pick.op].income {
                self.triggered.add(Flag::Income);
                record!(self.journal, "kind":"income", "unit":format!("a:{index}"),"amount":i.amount);
                self.dp = self.dp.saturating_add(i.amount).min(self.dp_cap);
                u.income = t.saturating_add(i.every);
            }
        }
        self.upkeep(s);
        if let Some(amount) = self.review.as_mut().and_then(|log| log.dp.get_mut(&t)) {
            *amount = Some(self.dp);
        }
        for (i, e) in self.active.iter_mut().enumerate() {
            if i != 0 && i & 127 == 0 && b.should_stop() {
                bail!("interrupted")
            }
            let def = &s.enemies[e.spawn.enemy];
            if let Some(born) = e.pending_born {
                if t < born {
                    continue;
                }
                e.pending_born = None;
                record!(self.journal,"kind":"born","unit":format!("e:{}",e.spawn.ordinal));
            }
            if let Some(until) = e.abilities.revive_until {
                if t < until {
                    continue;
                }
                e.revive(s, t);
                if let Some(winter) = def.abilities.winter {
                    self.triggered.add(Flag::WinterProtection);
                    record!(self.journal,"kind":"rebirth_protection","unit":format!("e:{}",e.spawn.ordinal),"until":t.saturating_add(winter.invincible));
                }
                record!(self.journal,"kind":"revive","unit":format!("e:{}",e.spawn.ordinal),"hp":e.hp);
            }
            if e.end_winter_protection(t) {
                record!(self.journal,"kind":"rebirth_protection_end","unit":format!("e:{}",e.spawn.ordinal));
            }
            if let Some(rule) = def.abilities.evade
                && e.hp > 0
            {
                e.refresh_evade(rule, t, false, &mut self.journal);
            }
            if def.abilities.invisible && !e.blocked() && e.abilities.visible_until == t && t > 0 {
                record!(self.journal,"kind":"invisible","unit":format!("e:{}",e.spawn.ordinal));
            }
            if e.hp <= 0 {
                continue;
            }
            e.weaknesses.retain(|d| d.until > t);
            e.necrosis_tick(s, &self.units, t, &mut self.journal);
            if e.hp <= 0 {
                continue;
            }
            if e.stats.regen_raw > 0 || e.escort.regen > 0. {
                self.triggered.add(Flag::Regeneration);
                let before = e.hp;
                e.hp = e.hp.heal(e.regeneration.advance(), e.stats.max_hp);
                if before != e.hp {
                    record!(self.journal, "kind":"regeneration", "unit":format!("e:{}",e.spawn.ordinal), "delta":e.hp-before);
                }
            }
            if e.weakened_until == t && e.attack_delta != 0. {
                e.attack_delta = 0.;
                record!(self.journal,"kind":"attack_modifier_end","unit":format!("e:{}",e.spawn.ordinal));
            }
            if e.arts_debuff.is_some_and(|d| d.until <= t) {
                e.arts_debuff = None;
            }
            if e.abilities.accelerate_at == t {
                self.triggered.add(Flag::BombDash);
                record!(self.journal,"kind":"bomb_dash","unit":format!("e:{}",e.spawn.ordinal),
                    "speed_scale":def.abilities.bomb.unwrap().speed_scale);
            }
            if e.stunned_until == t && t > 0 {
                record!(self.journal,"kind":"stun_end","unit":format!("e:{}",e.spawn.ordinal));
            }
            if e.bound_until == t && t > 0 {
                record!(self.journal,"kind":"bind_end","unit":format!("e:{}",e.spawn.ordinal));
            }
            if e.pauses_route(t) || t <= e.stunned_until.max(e.bound_until) {
                e.movement = e.movement.saturating_add(delta)
            }
        }
        self.terrain_tick(s)?;
        Ok(())
    }

    pub(super) fn move_enemy(&mut self, s: &Stage, i: usize) -> Result<()> {
        let t = self.tick;
        let e = &mut self.active[i];
        if e.pending_born.is_some()
            || e.pauses_route(t)
            || e.hp <= 0
            || t < e.stunned_until.max(e.bound_until)
        {
            return Ok(());
        }
        if self.pollution.enemies && self.storm_movement(s, i) {
            return Ok(());
        }
        let e = &mut self.active[i];
        e.advance_route(s, t, &self.barriers, &mut self.journal, &mut self.triggered);
        let track = e.track(s);
        if e.enters_hole(s) {
            self.triggered.add(Flag::Fall);
            record!(self.journal,"kind":"fall","unit":format!("e:{}",e.spawn.ordinal));
            e.hp = Hp::ZERO;
        } else if track.end == TrackEnd::Exit
            && s.enemies[e.spawn.enemy].can_exit
            && e.node + 1 == track.nodes.len()
        {
            let enemy = &s.enemies[e.spawn.enemy];
            self.resolved_required += usize::from(e.required(s));
            if e.identified()
                && let Some(rule) = enemy.identity_check()
            {
                let prior = self.dp_cap;
                self.dp_cap = self
                    .dp_cap
                    .checked_add(rule.max_cost)
                    .context("dp_cap_overflow")?
                    .min(s.rules.cap_ceiling);
                self.triggered.add(Flag::ResidentExit);
                record!(self.journal,"kind":"dp_cap","unit":format!("e:{}",e.spawn.ordinal),
                    "prior":prior,"delta":self.dp_cap-prior,"cap":self.dp_cap);
            }
            if e.spawn.unharmful || enemy.civilian() {
                self.triggered.add(Flag::Unharmful);
                self.unharmful_exits += 1;
                record!(self.journal,"kind":"unharmful_exit","unit":format!("e:{}",e.spawn.ordinal));
                e.hp = (-1).into();
                return Ok(());
            }
            let loss = enemy
                .life
                .with_context(|| format!("missing_enemy_life_point_reduce:{}", enemy.id))?;
            self.triggered.add(Flag::Leak);
            self.leaked += 1;
            record!(self.journal, "kind":"leak", "unit":format!("e:{}",e.spawn.ordinal),"life":loss);
            self.lives = self.lives.saturating_sub(loss);
            let cell = e.cell(s);
            self.first_leak.get_or_insert(Incident {
                tick: t,
                index: e.spawn.ordinal,
                hp: e.hp,
            });
            e.hp = (-1).into();
            let slots = self.slots(s);
            self.leak_resources.get_or_insert((self.dp, slots, cell));
        }
        Ok(())
    }

    fn stamp(&mut self, s: &Stage) {
        let mut h = self.trace;
        let mut push = |value: u64| h = (h ^ value).wrapping_mul(0x100_0000_01b3);
        push(self.tick as u64);
        if let Some(clock) = self.danger {
            push(clock.stamp());
        }
        push(self.dp as u64);
        if self.dp_cap != s.rules.cap {
            push(self.dp_cap as u64);
        }
        push(self.lives as u64);
        push(self.activations.len() as u64);
        push(self.kills as u64);
        push(self.required_kills as u64);
        self.reinforcements.stamp(&mut push);
        push(self.last_required_kill.unwrap_or(NEVER) as u64);
        if let Some(tick) = self.tersia_win_at {
            push(u64::from(tick))
        }
        push(self.resolved_required as u64);
        push(self.unharmful_exits as u64);
        push(self.civilian_casualties as u64);
        push(self.civilian_life_lost as u64);
        self.obstacles.stamp(&mut push);
        self.pollution.stamp(&mut push);
        for (&cell, &hp) in &self.barriers {
            push(u64::from(cell));
            push(hp.raw() as u64);
        }
        for shot in &self.hostile_shots {
            shot.stamp(&mut push);
        }
        push(self.leaked as u64);
        push(self.wave as u64);
        push(self.cursor as u64);
        push((self.cue_cursor as u64) | (u64::from(self.fragment_delay) << 32));
        for &locked in &self.locked_cards {
            push(locked as u64);
        }
        push(self.base as u64 | (u64::from(self.missing_base) << 32));
        push(self.spawned as u64);
        push(self.withdrawn as u64);
        push(self.deaths as u64);
        push(self.rng.digest);
        push((self.rng.map_count as u64) << 32 | self.rng.count as u64);
        for cell in self.sealed.cells() {
            push(cell as u64);
        }
        for &(cell, due) in &self.vents {
            push((cell as u64) << 32 | due as u64);
        }
        for blast in &self.explosions {
            blast.stamp(&mut push);
        }
        for shot in &self.projectiles {
            shot.stamp(&mut push);
        }
        for &cell in s.rules.devices.keys() {
            push(self.used_devices.has(cell) as u64);
        }
        for u in &self.units {
            if let Some(pending) = &u.windup {
                pending.stamp(&mut push);
            }
            push(u.preplaced as u64);
            push(u64::from(u.frost_speed_ratio.to_bits()));
            u.armor_loss.stamp(&mut push);
            u.afflictions.stamp(&mut push);
            push(
                u64::from(u.song.attack_ratio.to_bits()) << 32
                    | u64::from(u.song.defense_ratio.to_bits()),
            );
            push((u.song.attack as u64) << 32 | u64::from(u.song.defense as u32));
            push(u.song.recovery as u64);
            u.contamination.stamp(&mut push);
            if let Some(d) = u.doll {
                d.stamp(&mut push);
            }
            push((u.song.hp as u64) << 8 | u64::from(u.song.block as u8));
            u.storage.stamp(&mut push);
            push(u64::from(u.melee_bonus.0.to_bits()) << 32 | u64::from(u.melee_bonus.1.to_bits()));
            push(((u.pick.op as u64) << 48) | ((u.pick.cell as u64) << 32));
            push((u.pick.dir as u64) << 56 | (u.used as u64) << 48 | u.deployed as u64);
            push(u.next_search as u64 | ((u.continuing_attack as u64) << 32));
            push((u.ready as u64) << 32 | u.income as u64);
            push((u.skill_ready as u64) << 32 | u.until as u64);
            push((u.drone_stacks as u64) << 32 | u.sp as u64);
            push(u.drone_target.map_or(u64::MAX, |n| n as u64));
            push((u.paid as u64) << 32 | u.removed.unwrap_or(NEVER) as u64);
            push((u.block as u64) << 32 | u.toggle as u64);
            push((u.max_hp as u64) << 32 | u.attack_bonus.to_bits() as u64);
            push(u.ammo.unwrap_or(NEVER) as u64);
            if let Some(m) = u.magazine {
                m.stamp(&mut push);
            }
            push(u.last_stand_until.unwrap_or(NEVER) as u64);
            push(u.chill.stamp());
            for h in &u.healing {
                h.stamp(&mut push);
            }
            for &target in &u.buff_targets {
                push(target as u64);
            }
            for &(until, speed) in &u.slows {
                push((until as u64) << 32 | speed.to_bits() as u64);
            }
            if let Some(infection) = &u.infection {
                infection.stamp(&mut push);
            }
            push(u.hp.raw() as u64);
            u.regeneration.stamp(&mut push);
        }
        for summon in &self.summons {
            summon.stamp(&mut push);
        }
        for e in &self.active {
            push(((e.spawn.ordinal as u64) << 48) | ((e.cell(s) as u64) << 32));
            push(e.marked_by.map_or(u64::MAX, |n| n as u64));
            push(e.slow_until as u64);
            e.necrosis.stamp(&mut push);
            for w in &e.weaknesses {
                w.stamp(&mut push);
            }
            push(e.executed_by.map_or(u64::MAX, |i| i as u64));
            if let Some(debuff) = e.arts_debuff {
                push(debuff.until as u64);
                push((debuff.res as u32 as u64) << 32 | debuff.addition as u64);
            }
            if let Some(pending) = &e.windup {
                pending.stamp(&mut push);
            }
            if s.board.has_wind {
                push(e.wind.len() as u64);
                for w in &e.wind {
                    push(u64::from(w.device) << 32 | u64::from(w.check));
                    push(u64::from(w.delta.to_bits()));
                }
            }
            push(u64::from(e.pending_born.unwrap_or(NEVER)));
            push(e.preceding_units as u64);
            push(e.next_search as u64);
            push((e.velocity.row.to_bits() as u64) << 32 | e.velocity.col.to_bits() as u64);
            push((e.ready as u64) << 32 | e.movement as u64);
            push((e.blocked_at as u64) << 32 | e.node as u64);
            push((e.position.row.to_bits() as u64) << 32 | e.position.col.to_bits() as u64);
            push(e.stopped_by.map_or(u64::MAX, u64::from));
            e.stamp_detour(&mut push);
            if e.doll_slow != 0. {
                push(u64::from(e.doll_slow.to_bits()))
            }
            if let Some(state) = &e.evade {
                state.stamp(&mut push);
            }
            if let Some(state) = &e.tersia {
                state.stamp(&mut push);
                push(u64::from(e.spawn.gate));
            }
            if let Some(state) = &e.drama {
                state.stamp(&mut push);
            }
            if let Some(o) = &e.originium {
                o.stamp(&mut push);
            }
            if let Some(m) = &e.medic {
                m.stamp(&mut push);
            }
            if let Some(cell) = e.obstacle {
                push((1 << 62) | u64::from(cell));
            }
            push(e.blocked.map_or(u64::MAX, |n| n as u64));
            push(e.hp.raw() as u64);
            e.regeneration.stamp(&mut push);
            e.stamp_support(&mut push);
            if e.bound_until != 0 {
                push(e.bound_until as u64);
            }
            push((e.weakened_until as u64) << 32 | e.stunned_until as u64);
            push(e.attack_delta.to_bits() as u64);
            if let Some(link) = &e.engagement {
                link.stamp(&mut push);
            }
            push(e.abilities.revived as u64);
            if let Some(p) = e.abilities.identification {
                push((u64::from(p.start) << 32) | (u64::from(p.phase) << 16) | u64::from(p.count));
            }
            push(e.contact.unwrap_or(HIDDEN) as u64);
            if let Some(infection) = &e.infection {
                infection.stamp(&mut push);
            }
            push(
                (e.abilities.revive_until.unwrap_or(NEVER) as u64) << 32
                    | e.abilities.visible_until as u64,
            );
            push((e.abilities.next_blast as u64) << 32 | e.abilities.next_seal as u64);
            push((e.abilities.bomb_ready as u64) << 32 | e.abilities.accelerate_at as u64);
        }
        self.trace = h;
    }

    fn manual(&mut self, s: &Stage, op: &str) -> Result<()> {
        let index = self
            .active_operator(s, op)?
            .context("skill_operator_not_deployed")?;
        self.use_skill(s, index)
    }

    pub(super) fn begin_frame(&mut self, s: &Stage, b: &Budget) -> Result<()> {
        if b.should_stop() {
            bail!("interrupted")
        }
        let t = self.events;
        if let Some(log) = &mut self.journal {
            log.clear();
        }
        if let Some(log) = &mut self.rng.log {
            log.clear();
        }
        self.advance(s, t, b)?;
        self.timed_talents(s)?;
        self.frost_auras(s);
        self.tick_objects(s, b)?;
        if s.rules.environment.death_blast.is_some() {
            self.resolve_explosions(s)?;
        }
        Ok(())
    }

    pub(super) fn apply_order(
        &mut self,
        s: &Stage,
        order: &frames::Order,
        b: &Budget,
    ) -> Result<()> {
        match order {
            frames::Order::Deploy(a) => Pick::decode(a, s).and_then(|p| self.deploy(s, p, true)),
            frames::Order::Withdraw { operator, .. } => self.withdraw(s, operator),
            frames::Order::PlaceCrate { row, col, .. } => self.place_crate(s, b, *row, *col),
            frames::Order::WithdrawCrate { row, col, .. } => self.withdraw_crate(s, b, *row, *col),
            frames::Order::Device { row, col, .. } => self.device(s, *row, *col),
            frames::Order::Skill(a) => self.manual(s, &a.operator),
        }
    }

    pub(super) fn complete_frame(&mut self, s: &Stage, b: &Budget) -> Result<Option<End>> {
        self.spawn(s, b)?;
        self.events += 1;
        self.stamp(s);
        Ok(self.ended(s))
    }

    pub(super) fn step_commands(
        &mut self,
        s: &Stage,
        commands: Commands<'_>,
        cursor: &mut Cursor,
        b: &Budget,
    ) -> Result<Option<End>> {
        self.begin_frame(s, b)?;
        let t = self.tick;
        // 客户端在对象更新之后处理玩家和录像指令，波次协程随后推进。
        match commands {
            Commands::Draft(picks, tactics) => {
                if let Some(&p) = picks.get(cursor.actions)
                    && self
                        .units
                        .last()
                        .is_none_or(|u| t.saturating_sub(u.deployed) >= tactics.deploy_gap)
                    && self.can_deploy(s, p)
                {
                    self.deploy(s, p, false)?;
                    cursor.actions += 1;
                } else {
                    self.activate(s, tactics)?;
                }
            }
            Commands::Fixed(actions, skills) => {
                let mut deployed = false;
                if let Some(a) = actions.get(cursor.actions) {
                    ensure!(
                        a.tick >= t && a.tick > 0 && a.tick <= MAX_TIME,
                        "non_monotonic_action"
                    );
                    if a.tick == t {
                        self.deploy(s, Pick::decode(a, s)?, false)?;
                        cursor.actions += 1;
                        deployed = true;
                    }
                }
                if let Some(a) = skills.get(cursor.skills) {
                    ensure!(
                        a.tick >= t && a.tick > 0 && a.tick <= MAX_TIME,
                        "non_monotonic_skill"
                    );
                    if a.tick == t {
                        ensure!(!deployed, "conflicting_actions");
                        self.manual(s, &a.operator)?;
                        cursor.skills += 1;
                    }
                }
            }
            Commands::Ordered(orders) => {
                while let Some(order) = orders.get(cursor.actions) {
                    ensure!(order.tick() >= t, "non_monotonic_order");
                    if order.tick() > t {
                        break;
                    }
                    let result = self.apply_order(s, order, b);
                    result.with_context(|| format!("第 {t} 帧操作 {} 无法生效", cursor.actions))?;
                    cursor.actions += 1;
                }
            }
        }
        let end = self.complete_frame(s, b)?;
        ensure!(
            end.is_none() || end == Some(End::AwaitingInput) || !cursor.remaining(commands),
            "unplayed_action_after_tick_{t}"
        );
        Ok(end)
    }

    pub(super) fn run(
        &mut self,
        s: &Stage,
        commands: Commands<'_>,
        until: Option<u32>,
        b: &Budget,
    ) -> Result<Option<Outcome>> {
        let mut cursor = Cursor::default();
        loop {
            if until.is_some_and(|n| n < self.events) {
                ensure!(until == Some(self.tick), "observation_before_prefix");
                ensure!(
                    !cursor.remaining(commands),
                    "committed_action_after_observation"
                );
                return Ok(None);
            }
            if let Some(end) = self.step_commands(s, commands, &mut cursor, b)? {
                return Ok(Some(self.outcome(s, end)));
            }
        }
    }
}

pub(super) fn target(
    s: &Stage,
    a: Spawn,
    wave: usize,
    base: u32,
    tick: u32,
    offset: Point,
    preceding_units: usize,
) -> Target {
    let pending_born = (s.identity.spawn_clock == crate::SpawnClock::Queue && a.birth_delay != 0)
        .then(|| tick.saturating_add(a.birth_delay));
    let tick = pending_born.unwrap_or(tick);
    let mut e = Target {
        preceding_units,
        pending_born,
        spawn: a,
        wave,
        base,
        node: 0,
        hp: s.enemies[a.enemy].hp.into(),
        stats: danger::Stats::base(&s.enemies[a.enemy]),
        regeneration: health::Recovery::new(health::fixed(s.enemies[a.enemy].regeneration)),
        ready: tick.saturating_add(
            s.enemies[a.enemy]
                .motion
                .and_then(|m| m.start)
                .map_or(0, |seconds| (seconds * FPS as f32).round() as u32),
        ),
        windup: None,
        movement: tick,
        next_search: tick,
        velocity: Point::default(),
        wind: Vec::new(),
        position: s.tracks[a.track].nodes[0].destination.translated(offset),
        blocked_at: NEVER,
        blocked: None,
        obstacle: None,
        detour: None,
        tersia: s.enemies[a.enemy]
            .abilities
            .tersia
            .map(|r| tersia::State::new(r, tick)),
        evade: s.enemies[a.enemy]
            .abilities
            .evade
            .and_then(|r| evade::State::new(r, tick)),
        drama: drama::State::spawn(&s.enemies[a.enemy].abilities, tick, false),
        medic: None,
        originium: None,
        stopped_by: None,
        weakened_until: 0,
        attack_delta: 0.,
        stunned_until: 0,
        bound_until: 0,
        marked_by: None,
        slow_until: 0,
        doll_slow: 0.,
        executed_by: None,
        weaknesses: Vec::new(),
        arts_debuff: None,
        necrosis: element::Necrosis::default(),
        abilities: enemy::State::spawn(&s.enemies[a.enemy].abilities, tick, false),
        engagement: engagement::Engagement::new(&s.enemies[a.enemy], tick),
        summons: reinforcement::State::start(s, a.enemy, tick),
        escort: reinforcement::Escort::default(),
        infection: None,
        contact: None,
    };
    // 出生状态结束后才轮到移动状态首次更新。
    if a.birth_delay == 0
        && e.ready == tick
        && matches!(
            s.tracks[a.track].nodes.get(1).map(|n| n.after),
            Some(Timing::Travel(_))
        )
    {
        e.ready = tick.saturating_add(1);
    }
    e.movement = e.next(s, e.ready);
    e
}

// 只对固定的首波轨迹作对照，保留实际到达半径、转弯、传送和停留语义。
pub(crate) fn unopposed_exit(s: &Stage, a: Spawn, limit: u32, budget: &Budget) -> Option<u32> {
    let def = &s.enemies[a.enemy];
    let track = &s.tracks[a.track];
    if s.rules.environment.danger.is_some()
        || !s.rules.obstacle_presets.is_empty()
        || s.rules.crate_card.is_some()
        || !def.can_exit
        || track.nodes.iter().any(|n| n.after == Timing::Unreachable)
        || def.rooted
        || track.end != TrackEnd::Exit
        || a.unharmful
        || def.civilian()
        || track.random_range != Point::default()
        || def.abilities.bomb.is_some()
        || def.abilities.drama.is_some()
        || def.abilities.winter.is_some()
        || def.abilities.tersia.is_some()
        || def.abilities.dyegrd.is_some()
    {
        return None;
    }
    let a = Spawn {
        tick: a.reservation_tick,
        ..a
    };
    let mut e = target(
        s,
        a,
        0,
        0,
        if s.identity.spawn_clock == crate::SpawnClock::Queue {
            a.tick
        } else {
            a.tick.saturating_add(a.birth_delay)
        },
        Point::default(),
        0,
    );
    // 这条投影从出生就绪后的第一次移动开始。
    e.pending_born = None;
    let mut flags = frames::Triggered::default();
    let barriers = BTreeMap::new();
    while e.movement <= limit {
        let tick = e.movement;
        if tick % 512 == 0 && budget.should_stop() {
            return None;
        }
        e.advance_route(s, tick, &barriers, &mut None, &mut flags);
        if e.enters_hole(s) {
            return None;
        }
        if e.node + 1 == track.nodes.len() {
            return Some(tick);
        }
        if e.movement <= tick {
            return None;
        }
    }
    None
}
