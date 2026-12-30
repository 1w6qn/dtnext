use super::*;
use crate::stage::enemy::tersia::{Capture, Shield, Show};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Cast {
    Idle,
    Heal { release: u32, end: u32 },
    Capture { start: u32, end: u32, target: usize },
    Done,
}

#[derive(Clone, Copy, Serialize)]
pub(in crate::sim) struct Actor {
    next_heal: u32,
    cast: Cast,
    speed: f32,
    slow_until: u32,
    drift: Point,
}

impl Actor {
    pub(super) fn new(tick: u32, capture: Capture) -> Self {
        Self {
            next_heal: tick.saturating_add(capture.heal_initial),
            cast: Cast::Idle,
            speed: 1.,
            slow_until: 0,
            drift: Point::default(),
        }
    }
    pub(super) fn busy(&self, tick: u32) -> bool {
        self.drift != Point::default()
            || match self.cast {
                Cast::Capture { end, .. } | Cast::Heal { end, .. } => tick < end,
                _ => false,
            }
    }
    pub(super) fn stamp(&self, push: &mut impl FnMut(u64)) {
        push(u64::from(self.next_heal) << 32 | u64::from(self.slow_until));
        push(self.speed.to_bits().into());
        push(u64::from(self.drift.row.to_bits()) << 32 | u64::from(self.drift.col.to_bits()));
        match self.cast {
            Cast::Idle => push(0),
            Cast::Heal { release, end } => {
                push(1);
                push(u64::from(release) << 32 | u64::from(end));
            }
            Cast::Capture { start, end, target } => {
                push(2);
                push(u64::from(start) << 32 | u64::from(end));
                push(target as u64);
            }
            Cast::Done => push(3),
        }
    }
}

#[derive(Clone, Serialize)]
pub(in crate::sim) struct Scene {
    switch_at: u32,
    mode_at: u32,
    active: bool,
    revived: bool,
    spent: u32,
    fired: u8,
    seeking: Vec<Point>,
}

impl Scene {
    pub(super) fn new(tick: u32, show: Show) -> Self {
        let switch_at = tick.saturating_add(show.switch_initial);
        Self {
            switch_at,
            mode_at: switch_at
                .saturating_add(show.switch_cast)
                .saturating_add(show.transition),
            active: false,
            revived: false,
            spent: 0,
            fired: 0,
            seeking: Vec::new(),
        }
    }
    pub(super) fn busy(&self, tick: u32) -> bool {
        !self.revived && (self.switch_at..self.mode_at).contains(&tick)
    }
    pub(super) fn stamp(&self, push: &mut impl FnMut(u64)) {
        push(u64::from(self.switch_at) << 32 | u64::from(self.mode_at));
        push(
            u64::from(self.spent) << 32
                | u64::from(self.fired) << 8
                | u64::from(self.active) << 1
                | u64::from(self.revived),
        );
        push(self.seeking.len() as u64);
        for p in &self.seeking {
            push(u64::from(p.row.to_bits()) << 32 | u64::from(p.col.to_bits()))
        }
    }
}

impl Target {
    pub(in crate::sim) fn tersia_invincible(&self) -> bool {
        self.abilities.revived && matches!(self.tersia.as_deref(), Some(State::Lrssia(_)))
    }
    pub(in crate::sim) fn tersia_speed(&self) -> f32 {
        match self.tersia.as_deref() {
            Some(State::Lramiy(a)) => a.speed,
            _ => 1.,
        }
    }
}

impl World {
    pub(in crate::sim) fn tersia_win(&self) -> bool {
        self.tersia_win_at.is_some_and(|due| self.tick >= due)
    }
    pub(in crate::sim) fn tersia_pending(&self, s: &Stage) -> bool {
        !self.tersia_win()
            && s.enemies
                .iter()
                .any(|e| matches!(e.abilities.tersia, Some(Tersia::Lramiy { .. })))
    }

    fn reunion_heal(&mut self, s: &Stage, i: usize) {
        let source = &mut self.active[i];
        let heal = source.power(s, 1.);
        let before = source.hp;
        source.hp = before.heal(heal, source.stats.max_hp);
        self.triggered.add(Flag::TersiaHeal);
        record!(self.journal,"kind":"reunion_heal","unit":format!("e:{}",source.spawn.ordinal),
            "amount":source.hp-before,"hp":source.hp);
        // 双阵营全场，排除 lrssia[mark]，茧有 HEAL_FREE。演出预置只有一名可治疗干员。
        for (j, u) in self.units.iter_mut().enumerate() {
            if u.hp <= 0 {
                continue;
            }
            let before = u.hp;
            u.hp = before.heal(heal, u.max_hp);
            record!(self.journal,"kind":"reunion_heal","unit":format!("a:{j}"),
                "amount":u.hp-before,"hp":u.hp);
        }
    }

    pub(super) fn reunion_actor(&mut self, s: &Stage, i: usize, rule: Capture) -> Result<()> {
        let t = self.tick;
        let Some(&State::Lramiy(mut actor)) = self.active[i].tersia.as_deref() else {
            bail!("missing_reunion_actor_state")
        };
        let ordinal = self.active[i].spawn.ordinal;
        if t >= actor.slow_until {
            actor.speed = 1.;
        }
        let speed = actor.drift.row.hypot(actor.drift.col);
        if speed > 0. {
            let dt = STEP_SECONDS as f32;
            let reduced = speed - 9.81 * 0.5 * dt;
            if reduced <= 0.1 {
                actor.drift = Point::default()
            } else {
                actor.drift.row *= reduced / speed;
                actor.drift.col *= reduced / speed;
                let pos = self.active[i].position.translated(Point {
                    row: actor.drift.row * dt,
                    col: actor.drift.col * dt,
                });
                if pos
                    .cell(&s.board)
                    .is_some_and(|c| s.board.tiles[c as usize].fly)
                {
                    self.active[i].position = pos;
                } else {
                    actor.drift = Point::default()
                }
            }
        }
        match actor.cast {
            Cast::Heal { release, end } => {
                if t == release {
                    self.reunion_heal(s, i)
                }
                if t >= end {
                    actor.cast = Cast::Idle;
                }
            }
            Cast::Capture { start, end, target } => {
                if t >= end {
                    // ON_CAST_END 附加胜利 buff。FinishGame(WIN) 在这个 buff 结束后才执行。
                    self.tersia_win_at = Some(t.saturating_add(rule.win_delay));
                    actor.cast = Cast::Done;
                    record!(self.journal,"kind":"reunion_capture_end","unit":format!("e:{ordinal}"),
                        "win_at":self.tersia_win_at);
                } else if health::periodic(t.saturating_sub(start), rule.interval)
                    && let Some(e) = self.active.iter_mut().find(|e| e.spawn.ordinal == target)
                    && e.hp > 0
                    && !e.tersia_invincible()
                {
                    let before = e.hp;
                    e.lose_hp(s, rule.damage.into());
                    record!(self.journal,"kind":"reunion_capture_damage","unit":format!("e:{target}"),
                        "hp":e.hp,"damage":before-e.hp);
                }
            }
            Cast::Done if self.tersia_win_at == Some(t) => {
                self.triggered.add(Flag::TersiaFinish);
                record!(self.journal,"kind":"reunion_finish","unit":format!("e:{ordinal}"));
            }
            _ => {}
        }
        if matches!(actor.cast, Cast::Idle) && actor.drift == Point::default() {
            if t >= actor.next_heal {
                let end = t.saturating_add(rule.heal_cast);
                actor.cast = Cast::Heal {
                    release: t.saturating_add(rule.heal_windup),
                    end,
                };
                actor.next_heal = end.saturating_add(rule.heal_cooldown);
                record!(self.journal,"kind":"reunion_heal_start","unit":format!("e:{ordinal}"),"end":end);
            } else if let Some(e) = self.active.iter().find(|e| {
                matches!(e.tersia.as_deref(), Some(State::Lrssia(_)))
                    && e.hp > 0
                    && e.cell(s) != HIDDEN
                    && e.position.distance2(self.active[i].position) <= (rule.radius + 0.1).powi(2)
            }) {
                let target = e.spawn.ordinal;
                let end = t.saturating_add(rule.duration);
                actor.cast = Cast::Capture {
                    start: t,
                    end,
                    target,
                };
                self.triggered.add(Flag::TersiaCapture);
                record!(self.journal,"kind":"reunion_capture","unit":format!("e:{ordinal}"),
                    "target":format!("e:{target}"),"end":end);
            }
        }
        if let Some(State::Lramiy(a)) = self.active[i].tersia.as_deref_mut() {
            *a = actor;
        }
        Ok(())
    }

    pub(super) fn reunion_scene(&mut self, s: &Stage, i: usize, show: Show) -> Result<()> {
        let source = &mut self.active[i];
        let Some(State::Lrssia(scene)) = source.tersia.as_deref_mut() else {
            bail!("missing_reunion_scene_state")
        };
        let t = self.tick;
        let ordinal = source.spawn.ordinal;
        if source.abilities.revived {
            if !scene.revived {
                scene.revived = true;
                scene.seeking.clear();
                self.triggered.add(Flag::TersiaRevive);
                record!(self.journal,"kind":"reunion_revive","unit":format!("e:{ordinal}"));
            }
            return Ok(());
        }
        if scene.active || t < scene.mode_at {
            return Ok(());
        }
        scene.active = true;
        self.triggered.add(Flag::TersiaSwitch);
        let origin = source.position;
        record!(self.journal,"kind":"reunion_switch","unit":format!("e:{ordinal}"));
        for j in 0..self.units.len() {
            if self.units[j].hp > 0 {
                let before = self.units[j].hp;
                self.take_damage(s, j, show.burst_damage.into());
                record!(self.journal,"kind":"reunion_burst","unit":format!("a:{j}"),"damage":before-self.units[j].hp);
            }
        }
        if let Some(j) = self.reunion_recipient(s) {
            self.reunion_hit(
                s,
                j,
                origin,
                show.burst_damage.into(),
                show.burst_speed,
                show.burst_slow_duration,
                show.burst_impulse,
            );
        }
        Ok(())
    }

    fn reunion_recipient(&self, s: &Stage) -> Option<usize> {
        self.active.iter().position(|e| {
            matches!(e.tersia.as_deref(), Some(State::Lramiy(_))) && e.hp > 0 && e.cell(s) != HIDDEN
        })
    }

    fn reunion_hit(
        &mut self,
        s: &Stage,
        j: usize,
        origin: Point,
        amount: Hp,
        slow: f32,
        duration: u32,
        force: f32,
    ) {
        let target = &mut self.active[j];
        let before = target.hp;
        // block_spw_dmg 只取消来自敌对阵营的伤害。演出角色间的攻击不走玩家免伤过滤。
        target.lose_hp(s, amount);
        self.triggered.add(Flag::TersiaHit);
        record!(self.journal,"kind":"reunion_hit","unit":format!("e:{}",target.spawn.ordinal),
            "hp":target.hp,"damage":before-target.hp,"slow":slow,"duration":duration);
        if target.hp <= 0 {
            return;
        }
        let Some(State::Lramiy(a)) = target.tersia.as_deref_mut() else {
            return;
        };
        a.speed = (1. + slow).max(0.);
        a.slow_until = self.tick.saturating_add(duration);
        let distance = origin.distance2(target.position).sqrt();
        if force > 0. && distance > 0. {
            let k = force / distance;
            a.drift.row += (target.position.row - origin.row) * k;
            a.drift.col += (target.position.col - origin.col) * k;
            target.velocity = Point::default();
            self.triggered.add(Flag::TersiaPush);
            record!(self.journal,"kind":"reunion_push","unit":format!("e:{}",target.spawn.ordinal),"velocity":a.drift);
        }
    }

    fn reunion_projectile(&mut self, s: &Stage, j: usize, i: usize, shield: Shield) {
        let source = &self.active[i];
        let target = &self.active[j];
        let amount = damage(
            source.power(s, shield.orbit.scale),
            target.stats.defense,
            target.stats.res,
            Effect::Arts,
        );
        self.reunion_hit(
            s,
            j,
            source.position,
            amount,
            shield.slow,
            shield.slow_duration,
            shield.impulse,
        );
    }

    pub(super) fn reunion_shields(&mut self, s: &Stage, i: usize, show: Show) -> Result<()> {
        let source = &self.active[i];
        let Some(State::Lrssia(scene)) = source.tersia.as_deref() else {
            bail!("missing_reunion_scene_state")
        };
        if source.hp <= 0 || !scene.active || scene.revived || source.cell(s) == HIDDEN {
            return Ok(());
        }
        let t = self.tick;
        let elapsed = t.saturating_sub(scene.mode_at);
        let origin = source.position;
        let ordinal = source.spawn.ordinal;
        let mut spent = scene.spent;
        let mut fired = scene.fired;
        let first = show.first_initial.saturating_add(show.first_windup);
        for (ring, shield) in show.shields.iter().copied().enumerate() {
            let start = first.saturating_add(shield.start);
            if elapsed < start || elapsed >= start + shield.lifetime {
                continue;
            }
            if elapsed == start {
                self.triggered.add(Flag::TersiaOrbit);
                record!(self.journal,"kind":"reunion_shield","unit":format!("e:{ordinal}"),
                    "ring":ring,"count":shield.orbit.count,"radius":shield.orbit.radius);
            }
            // 此演出的每圈寿命都短于该圈微尘冷却，单枚最多命中一次。
            for orb in 0..usize::from(shield.orbit.count) {
                let bit = 1_u32 << (ring * 8 + orb);
                if spent & bit != 0 {
                    continue;
                }
                let pos = orb_center(origin, shield.orbit, orb, elapsed - start);
                if let Some(j) = self.reunion_recipient(s)
                    && self.active[j].position.distance2(pos)
                        <= (shield.orbit.hit_radius + 0.25).powi(2)
                {
                    self.reunion_projectile(s, j, i, shield);
                    spent |= bit;
                } else if let Some(j) = self.units.iter().position(|u| {
                    u.hp > 0
                        && s.board.center(u.pick.cell).distance2(pos)
                            <= (shield.orbit.hit_radius + 0.25).powi(2)
                }) {
                    let amount = damage(
                        self.active[i].power(s, shield.orbit.scale),
                        0,
                        s.ops[self.units[j].pick.op].res,
                        Effect::Arts,
                    );
                    let before = self.units[j].hp;
                    self.take_damage(s, j, amount);
                    self.triggered.add(Flag::TersiaHit);
                    record!(self.journal,"kind":"reunion_hit","unit":format!("a:{j}"),"damage":before-self.units[j].hp);
                    spent |= bit;
                }
            }
        }
        let Some(State::Lrssia(scene)) = self.active[i].tersia.as_deref_mut() else {
            unreachable!()
        };
        scene.spent = spent;
        let mut seeking = std::mem::take(&mut scene.seeking);
        let second = show.second_initial + show.second_windup;
        if elapsed >= second && fired < show.salvo_count {
            let age = elapsed - second;
            if age == 0 || health::periodic(age, show.salvo_interval) {
                fired += 1;
                self.triggered.add(Flag::TersiaOrbit);
                record!(self.journal,"kind":"reunion_salvo","unit":format!("e:{ordinal}"),"index":fired);
            }
        }
        scene.fired = fired;
        let speed = show.salvo_speed * STEP_SECONDS as f32;
        let mut hits = 0;
        if let Some(j) = self.reunion_recipient(s) {
            let target = self.active[j].position;
            seeking.retain_mut(|pos| {
                let d = pos.distance2(target).sqrt();
                if d <= speed {
                    hits += 1;
                    false
                } else {
                    *pos = pos.towards(target, speed / d);
                    true
                }
            });
            for _ in 0..hits {
                if self.active[j].hp > 0 {
                    self.reunion_projectile(s, j, i, show.salvo)
                }
            }
            if let Some(age) = elapsed.checked_sub(second + show.salvo_orbit)
                && (age == 0 || health::periodic(age, show.salvo_interval))
                && f64::from(age) * STEP_SECONDS + 1e-5
                    < f64::from(show.salvo_interval) * f64::from(fired)
            {
                seeking.push(orb_center(origin, show.salvo.orbit, 0, show.salvo_orbit));
            }
        } else {
            seeking.clear()
        }
        if let Some(State::Lrssia(scene)) = self.active[i].tersia.as_deref_mut() {
            scene.seeking = seeking;
        }
        Ok(())
    }
}
