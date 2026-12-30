use super::*;
mod returning;

#[derive(Clone)]
pub(in crate::sim) struct Windup {
    attack: Attack,
    aims: Vec<Mark>,
    release: u32,
    speed: Option<f32>,
    arc: Option<crate::roster::timing::Arc>,
    input: Option<Point>,
}

#[derive(Clone)]
pub(in crate::sim) struct Flight {
    attack: Attack,
    ordinal: Mark,
    visited: Vec<Mark>,
    initial_power: i32,
    path: projectile::Path,
    returning: Option<returning::Trip>,
}

impl Windup {
    pub(in crate::sim) fn stamp(&self, mut push: impl FnMut(u64)) {
        self.attack.stamp(&mut push);
        push(self.release as u64);
        push(self.speed.unwrap_or_default().to_bits() as u64);
        projectile::stamp_arc(self.arc, &mut push);
        if let Some(p) = self.input {
            push(u64::from(p.row.to_bits()) << 32 | u64::from(p.col.to_bits()));
        }
        for &n in &self.aims {
            push(n.stamp());
        }
    }

    pub(in crate::sim) fn view(&self) -> serde_json::Value {
        let mut row = serde_json::json!({"began":self.attack.tick,"release":self.release,
            "targets":self.aims.iter().map(|&n|self.attack.name(n)).collect::<Vec<_>>(),
            "power":self.attack.power,"weaken":self.attack.weaken,"effect":self.attack.effect,"speed":self.speed,"arc":self.arc});
        if let Some(input) = self.input {
            row["input"] = serde_json::json!(input);
        }
        row
    }
}

impl Flight {
    fn jump(&self, s: &Stage, w: &World, point: Point) -> Option<Self> {
        let op = &s.ops[self.attack.op];
        let chain = op.traits.specialty.chain?;
        let hop = self.visited.len() + 1;
        if hop >= chain.targets as usize {
            return None;
        }
        let fresh = |n| n != self.ordinal && !self.visited.contains(&n);
        let next = if self.attack.effect == Effect::Heal {
            let range = op.traits.jump_range.as_ref()?;
            let Mark::Unit(index) = self.ordinal else {
                return None;
            };
            let origin = s.board.rc(w.units[index].pick.cell);
            Mark::Unit(
                w.units
                    .iter()
                    .enumerate()
                    .filter(|(n, u)| {
                        let pos = s.board.rc(u.pick.cell);
                        fresh(Mark::Unit(*n))
                            && u.hp > 0
                            && !u.switching()
                            && !s.ops[u.pick.op].traits.unhealable
                            && range.contains(&(pos.0 - origin.0, pos.1 - origin.1))
                    })
                    .min_by(|(i, a), (j, b)| {
                        (i128::from(a.hp.raw()) * i128::from(b.max_hp))
                            .cmp(&(i128::from(b.hp.raw()) * i128::from(a.max_hp)))
                            .then(j.cmp(i))
                    })?
                    .0,
            )
        } else {
            w.active
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    fresh(Mark::Unit(e.spawn.ordinal))
                        && e.targetable(s, w.tick)
                        && (self.attack.air || !e.air(s))
                        && e.overlaps(s, point, 1.7)
                })
                .map(|(index, e)| {
                    (
                        Reverse(s.enemies[e.spawn.enemy].taunt),
                        e.distance_priority(s),
                        index,
                        Mark::Unit(e.spawn.ordinal),
                    )
                })
                .chain(w.barriers.iter().filter_map(|(&cell, &hp)| {
                    let wall = &s.rules.roadblocks[&cell];
                    (hp > 0
                        && fresh(Mark::Barrier(cell))
                        && s.board.center(cell).distance2(point) <= (1.7 + wall.hit_radius).powi(2))
                    .then_some((
                        Reverse(wall.taunt),
                        i64::MAX,
                        usize::from(cell),
                        Mark::Barrier(cell),
                    ))
                }))
                .min()?
                .3
        };
        let mut shot = self.clone();
        shot.visited.push(self.ordinal);
        shot.path.jump(point);
        shot.ordinal = next;
        shot.attack.tick = w.tick;
        shot.attack.power =
            (self.initial_power as f32 * chain.scale.powi(hop as i32)).round() as i32;
        shot.attack.kill_dp = 0;
        shot.attack.skill_heal = 0;
        Some(shot)
    }
    pub(in crate::sim) fn stamp(&self, mut push: impl FnMut(u64)) {
        self.attack.stamp(&mut push);
        push(self.ordinal.stamp());
        push(self.initial_power as u64);
        push(self.visited.len() as u64);
        for &v in &self.visited {
            push(v.stamp());
        }
        if let Some(trip) = self.returning {
            trip.stamp(&mut push);
        }
        self.path.stamp(push);
    }
    pub(in crate::sim) fn view(&self) -> serde_json::Value {
        let mut row = self.path.describe(serde_json::json!({"unit":format!("a:{}",self.attack.index),"target":self.attack.name(self.ordinal),
            "initial_power":self.initial_power,"visited":self.visited.iter().map(|&n|self.attack.name(n)).collect::<Vec<_>>(),
            "released":self.attack.tick,
            "power":self.attack.power,"effect":self.attack.effect}));
        if let Some(trip) = self.returning {
            trip.describe(&mut row);
        }
        row
    }
}

impl Attack {
    fn stamp(&self, push: &mut impl FnMut(u64)) {
        push((self.index as u64) << 32 | u64::from(self.tick));
        push((self.panel as u64) << 32 | u64::from(self.power as u32));
        push((self.times as u64) << 32 | u64::from(self.cooldown));
        push(u64::from(self.radius.to_bits()) << 32 | u64::from(self.afterimage_prob.to_bits()));
        push(self.effect as u64);
        push(self.strike_skill as u64 | (u64::from(self.bind) << 1));
        if let Some((delta, duration)) = self.weaken {
            push((delta.to_bits() as u64) << 32 | duration as u64);
        }
    }

    fn name(&self, target: Mark) -> String {
        target.name(self.effect == Effect::Heal)
    }

    pub(super) fn injured(&self, s: &Stage, w: &World, chosen: &[usize]) -> Option<usize> {
        let mut best: Option<usize> = None;
        for (idx, u) in w.units.iter().enumerate() {
            if u.hp <= 0
                || u.switching()
                || u.hp >= u.max_hp
                || self
                    .heal_below
                    .is_some_and(|v| u.hp.as_f32() >= u.max_hp as f32 * v)
                || s.ops[u.pick.op].traits.unhealable
                || !self.mask.has(u.pick.cell)
                || chosen.contains(&idx)
            {
                continue;
            }
            if best.is_none_or(|prev| {
                i128::from(u.hp.raw()) * i128::from(w.units[prev].max_hp)
                    < i128::from(w.units[prev].hp.raw()) * i128::from(u.max_hp)
            }) {
                best = Some(idx);
            }
        }

        best
    }

    fn select(&self, s: &Stage, w: &World, b: &Budget) -> Result<Vec<Mark>> {
        let mut chosen = Vec::new();
        if self.effect == Effect::Heal {
            let mut injured = Vec::new();
            for _ in 0..self.targets {
                let Some(i) = self.injured(s, w, &injured) else {
                    break;
                };
                injured.push(i);
            }
            return Ok(injured.into_iter().map(Mark::Unit).collect());
        }
        if self.all_targets {
            let air_only = w.units[self.index].blocks_air(s);
            for e in &w.active {
                if e.targetable(s, self.tick)
                    && (e.blocked == Some(self.index) || e.in_range(s, &self.mask))
                    && (self.air || !e.air(s))
                    && (!air_only || e.air(s))
                {
                    chosen.push(Mark::Unit(e.spawn.ordinal));
                }
            }
            for (&cell, &hp) in &w.barriers {
                if hp > 0 && self.mask.has(cell) && !self.fortress_melee && !air_only {
                    chosen.push(Mark::Barrier(cell));
                }
            }
        } else {
            for _ in 0..self.targets {
                let Some(mark) = self.next_target(s, w, &chosen, b)? else {
                    break;
                };
                chosen.push(mark);
            }
        }
        Ok(chosen)
    }

    fn destination(&self, s: &Stage, w: &World, target: Mark) -> Option<(Mark, Point)> {
        match target {
            Mark::Unit(n) if self.effect == Effect::Heal => {
                let u = w.units.get(n)?;
                (u.hp > 0 && !u.switching()).then(|| (target, s.board.center(u.pick.cell)))
            }
            Mark::Unit(n) => {
                let (idx, enemy) = w
                    .active
                    .iter()
                    .enumerate()
                    .find(|(_, e)| e.spawn.ordinal == n)?;
                (enemy.hp > 0 && enemy.cell(s) != HIDDEN)
                    .then_some((Mark::Unit(idx), enemy.position))
            }
            Mark::Barrier(cell) => (w.barriers[&cell] > 0).then(|| (target, s.board.center(cell))),
        }
    }

    fn apply(&mut self, s: &Stage, w: &mut World, target: Mark) -> Result<()> {
        self.tick = w.tick;
        let op = &s.ops[self.op];
        let area = op.aoe && !self.all_targets && !self.fortress_melee;
        match target {
            Mark::Unit(idx) if self.effect == Effect::Heal => {
                self.heal(s, &mut w.units, idx, &mut w.journal)
            }
            Mark::Unit(idx) => {
                self.impact(s, idx, w)?;
                if area && !w.barriers.is_empty() {
                    self.splash_barriers(s, w, w.active[idx].position, None);
                }
            }
            Mark::Barrier(cell) => {
                self.strike_barrier(s, w, cell, 1., !self.all_targets);
                if area {
                    let center = s.board.center(cell);
                    for index in 0..w.active.len() {
                        let e = &w.active[index];
                        if e.targetable(s, self.tick)
                            && e.overlaps(s, center, self.radius)
                            && (!e.air(s) || self.air)
                        {
                            self.splash = true;
                            self.hit(s, w, index, op.traits.splash_scale.unwrap_or(1.), false)?;
                        }
                    }
                    self.splash_barriers(s, w, center, Some(cell));
                }
            }
        }
        Ok(())
    }
}

impl World {
    pub(in crate::sim) fn interrupt_windup(&mut self, index: usize, reason: &str) {
        if self.units[index]
            .magazine
            .as_mut()
            .is_some_and(hunter::Magazine::cancel)
        {
            record!(self.journal,"kind":"reload_cancelled","unit":format!("a:{index}"),"reason":reason);
        }
        self.units[index].continuing_attack = false;
        self.units[index].storage.restart_idle();
        if self.units[index].windup.take().is_some() {
            record!(self.journal,"kind":"attack_interrupted","unit":format!("a:{index}"),"reason":reason);
        }
    }

    pub(super) fn try_attack(&mut self, s: &Stage, b: &Budget, j: usize) -> Result<()> {
        let u = &self.units[j];
        if u.hp <= 0 || u.switching() || u.chill.frozen_until > self.tick {
            self.interrupt_windup(j, "disabled");
            return Ok(());
        }
        if u.magazine.is_some() && self.wait_for_reload(s, j)? {
            return Ok(());
        }
        let u = &self.units[j];
        if let Some(wait) = &u.windup {
            if self.tick < wait.release {
                return Ok(());
            }
            let pending = self.units[j].windup.take().unwrap();
            return self.launch(s, b, *pending);
        }
        if u.ready > self.tick {
            return Ok(());
        }
        let op = &s.ops[u.pick.op];
        if op.kind == "loopshooter"
            && self
                .projectiles
                .iter()
                .any(|p| p.attack.index == j && p.returning.is_some())
        {
            return Ok(());
        }
        let doll = u.substitute(op);
        if doll.map_or(op.effect, |d| d.effect) == Effect::None
            || ((op.traits.specialty.shelter.is_some() || op.traits.specialty.liberation.is_some())
                && self.tick >= u.until)
        {
            return Ok(());
        }
        let mut attack = Attack::prepare(s, j, u, op, self.tick, doll.is_none())?;
        if attack.effect != Effect::Heal
            && self.tick < u.until
            && matches!(
                op.skill,
                Some(Skill::Window {
                    stop_attack: true,
                    ..
                })
            )
        {
            self.units[j].continuing_attack = false;
            self.units[j].storage.restart_idle();
            return Ok(());
        }
        if u.next_search > self.tick {
            return Ok(());
        }
        self.triggered.add(Flag::TargetPoll);
        let mut aims = attack.select(s, self, b)?;
        if aims.is_empty()
            && attack.strike_skill
            && attack.heal_below.is_some()
            && op.effect != Effect::Heal
        {
            attack = Attack::prepare(s, j, u, op, self.tick, false)?;
            aims = attack.select(s, self, b)?;
        }
        if let (Some(spec), Some(magazine)) = (op.traits.hunter, u.magazine)
            && magazine.needs_reload(spec, aims.is_empty())
        {
            return self.begin_reload(j, spec);
        }
        if aims.is_empty() {
            if let Some(magazine) = self.units[j].magazine.as_mut() {
                magazine.cancel();
            }
            self.units[j].continuing_attack = false;
            self.units[j].next_search = self.tick.saturating_add(3);
            if op.traits.specialty.storage.is_some()
                && self.units[j].storage.idle(op, self.tick, attack.cooldown)
            {
                self.triggered.add(Flag::Energy);
                record!(self.journal,"kind":"store_energy","unit":format!("a:{j}"),"amount":1);
            }
            return Ok(());
        }
        let mut profile = s.timings[u.pick.op];
        if doll.is_some() {
            let motion = profile.doll.context("missing_doll_motion")?;
            self.triggered.add(Flag::DollAttack);
            profile.opener = motion.opener;
            profile.attack = motion.attack;
            profile.playback = motion.playback;
            profile.projectile_speed = motion.projectile_speed;
            profile.projectile_arc = None;
            profile.projectile_required = motion.projectile_speed.is_some();
        }
        let uses_skill = self.tick < u.until || u.toggle || attack.strike_skill;
        let skill = uses_skill && !profile.uses_ordinary_skill(op.skill.as_ref());
        if uses_skill && !skill {
            self.triggered.add(Flag::OrdinarySkillAttack);
        }
        let hunter = if skill {
            profile.hunter_skill
        } else {
            profile.hunter
        };
        let opener = if u.continuing_attack {
            None
        } else if let Some(m) = hunter {
            let start = if u.magazine.is_some_and(hunter::Magazine::after_reload) {
                m.break_opener
            } else {
                m.attack_opener
            };
            (start > 0.).then_some(start)
        } else if skill {
            None
        } else {
            profile.opener
        };
        let (time, timing, speed, arc) = if skill {
            (
                profile.skill_attack,
                profile.skill_playback,
                profile.skill_projectile_speed,
                profile.skill_projectile_arc,
            )
        } else {
            (
                profile.attack,
                profile.playback,
                profile.projectile_speed,
                profile.projectile_arc,
            )
        };
        if op.kind == "loopshooter"
            && (profile.returning.is_none()
                || speed.is_none()
                || time.is_none()
                || (skill
                    && !attack.strike_skill
                    && (attack.times != 2
                        || arc.is_none()
                        || profile
                            .returning
                            .is_none_or(|r| r.additional_delay.is_none()))))
        {
            self.triggered.add(Flag::MissingProjectile);
            if time.is_none() {
                self.triggered.add(Flag::MissingTiming);
            }
            return Ok(());
        }
        if attack.effect != Effect::Heal {
            attack.proc(op, &mut self.rng, aims[0])?;
            if op.kind == "loopshooter" && op.traits.strike_proc.is_some() {
                self.triggered.add(Flag::Proc);
            }
        }
        // AttackState.OnEnter 传 firstAttack=true，持续出手时只计单次攻击动作。
        self.units[j].continuing_attack = hunter.is_some() || !skill && profile.opener.is_some();
        if opener.is_some() {
            self.triggered.add(Flag::Opener);
        }
        let delay = time.map_or(0, |seconds| {
            let begin = opener.unwrap_or_default();
            playback::release(
                seconds + begin,
                timing.map(|mut playback| {
                    playback.duration += begin;
                    playback
                }),
                attack.base_attack_time,
                attack.speed,
                &mut attack.cooldown,
                &mut self.triggered,
            )
        });
        if profile.projectile_required && speed.is_none() {
            self.triggered.add(Flag::MissingProjectile);
        }
        if time.is_none() {
            self.triggered.add(Flag::MissingTiming);
        }
        self.units[j].storage.restart_idle();
        let release = self.tick.saturating_add(delay);
        let input = if op.kind == "loopshooter" && arc.is_some() {
            attack.destination(s, self, aims[0]).map(|(_, point)| point)
        } else {
            None
        };
        let pending = Windup {
            attack,
            aims,
            release,
            speed,
            arc,
            input,
        };
        if delay == 0 {
            return self.launch(s, b, pending);
        }
        self.triggered.add(Flag::Windup);
        record!(self.journal,"kind":"windup","unit":format!("a:{j}"),"release":release,
            "targets":pending.aims.iter().map(|&n|pending.attack.name(n)).collect::<Vec<_>>());
        let unit = &mut self.units[j];
        unit.ready = self.tick.saturating_add(pending.attack.cooldown);
        unit.windup = Some(Box::new(pending));
        Ok(())
    }
    fn launch(&mut self, s: &Stage, b: &Budget, pending: Windup) -> Result<()> {
        let Windup {
            mut attack,
            mut aims,
            speed,
            arc,
            input,
            ..
        } = pending;
        let j = attack.index;
        let op = &s.ops[attack.op];
        let began = attack.tick;
        attack.tick = self.tick;
        if attack.all_targets && began < self.tick {
            aims = attack.select(s, self, b)?;
        }
        if input.is_none() {
            aims.retain(|&n| attack.destination(s, self, n).is_some());
        }
        if aims.is_empty() {
            record!(self.journal,"kind":"attack_interrupted","unit":format!("a:{j}"),"reason":"lost_target");
            return Ok(());
        }
        if began < self.tick {
            record!(self.journal,"kind":"release","unit":format!("a:{j}"),
                "targets":aims.iter().map(|&n|attack.name(n)).collect::<Vec<_>>());
        }
        let actor = &mut self.units[j];
        if let Some(magazine) = &mut actor.magazine {
            let loaded = magazine.consume()?;
            self.triggered.add(Flag::HunterShot);
            record!(self.journal,"kind":"hunter_shot","unit":format!("a:{j}"),"loaded":loaded);
        }
        let stored = actor.storage.release();
        if stored > 0 {
            self.triggered.add(Flag::Energy);
            if speed.is_none() {
                attack.times = attack.times.saturating_add(i32::from(stored));
                self.triggered.add(Flag::MissingProjectile);
            }
            record!(self.journal,"kind":"release_energy","unit":format!("a:{j}"),"amount":stored);
        }
        actor.ready = began.saturating_add(attack.cooldown);
        if let Some(Skill::Strike {
            time_charge: true,
            charge_frames,
            ..
        }) = op.skill
        {
            if attack.strike_skill {
                actor.sp = actor.sp.saturating_sub(charge_frames);
            }
        } else if matches!(op.skill, Some(Skill::Strike { .. })) {
            actor.sp = attack.next_sp;
        }
        let origin = s.board.center(actor.pick.cell);
        if op.traits.specialty.chain.is_some() {
            self.triggered.add(if attack.effect == Effect::Heal {
                Flag::ChainHeal
            } else {
                Flag::ChainDamage
            });
            if speed.is_none() {
                self.triggered.add(Flag::MissingJump);
            }
        }
        if let Some(speed) = speed {
            self.triggered.add(Flag::Projectile);
            if stored > 0 {
                aims.extend(std::iter::repeat_n(aims[0], usize::from(stored)));
            }
            for n in aims {
                if op.kind == "loopshooter" {
                    self.launch_returning(s, &attack, n, origin, speed, arc, input)?;
                    continue;
                }
                record!(self.journal,"kind":"projectile","unit":format!("a:{j}"),"target":attack.name(n),"speed":speed);
                let endpoint = if let Some(arc) = arc {
                    self.triggered.add(Flag::CurvedShot);
                    Some((
                        arc,
                        attack
                            .destination(s, self, n)
                            .context("missing_launch_target")?
                            .1,
                    ))
                } else {
                    None
                };
                self.projectiles.push(Flight {
                    attack: attack.clone(),
                    ordinal: n,
                    visited: Vec::new(),
                    initial_power: attack.power,
                    path: projectile::Path::new(origin, speed, endpoint),
                    returning: None,
                });
                attack.kill_dp = 0;
                attack.skill_heal = 0;
            }
        } else {
            for n in aims {
                if let Some((idx, _)) = attack.destination(s, self, n) {
                    attack.apply(s, self, idx)?;
                }
            }
            self.settle(s, attack)?;
        }
        self.gain_charge(s, j, false);
        self.consume_ammo(s, j);
        Ok(())
    }

    pub(super) fn advance_projectiles(&mut self, s: &Stage) -> Result<()> {
        let mut i = 0;
        // 连锁弹体在命中后入队，同一逻辑帧不会推进第二段轨迹。
        for _ in 0..self.projectiles.len() {
            let shot = &self.projectiles[i];
            if let Some(trip) = shot.returning {
                if self.advance_returning(s, i, trip)? {
                    i += 1;
                } else {
                    self.projectiles.remove(i);
                }
                continue;
            }
            let Some((idx, point)) = shot.attack.destination(s, self, shot.ordinal) else {
                record!(self.journal,"kind":"miss","unit":format!("a:{}",shot.attack.index),
                    "target":shot.attack.name(shot.ordinal),"reason":"lost_target");
                self.projectiles.remove(i);
                continue;
            };
            if !self.projectiles[i].path.advance(point) {
                i += 1;
                continue;
            }
            let mut shot = self.projectiles.remove(i);
            let next = shot.jump(s, self, point);
            shot.attack.apply(s, self, idx)?;
            self.settle(s, shot.attack)?;
            if let Some(next) = next {
                record!(self.journal,"kind":"chain_jump","unit":format!("a:{}",next.attack.index),
                    "from":next.attack.name(shot.ordinal),"target":next.attack.name(next.ordinal),
                    "hop":next.visited.len(),"power":next.attack.power);
                self.projectiles.push(next);
            }
        }
        Ok(())
    }
}
