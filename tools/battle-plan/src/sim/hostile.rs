use super::*;
use crate::{
    roster::timing::enemy::Attack,
    stage::{
        Enemy,
        enemy::{NeutralRule, PatrolFilter, Spawning},
    },
};
use frames::Flag;
use std::cmp::Reverse;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Aim {
    Operator(usize),
    Civilian(usize),
    Foe(usize),
    Obstacle(u16, u32),
}

impl Aim {
    fn id(self) -> String {
        match self {
            Self::Obstacle(_, id) => format!("o:{id}"),
            Self::Operator(i) => format!("a:{i}"),
            Self::Civilian(n) | Self::Foe(n) => format!("e:{n}"),
        }
    }

    fn stamp(self) -> u64 {
        match self {
            Self::Obstacle(cell, id) => (1 << 61) | (u64::from(cell) << 32) | u64::from(id),
            Self::Operator(j) => j as u64,
            Self::Civilian(n) => (1 << 63) | n as u64,
            Self::Foe(n) => (1 << 62) | n as u64,
        }
    }

    fn location(self, w: &World, s: &Stage) -> Option<(usize, Point)> {
        match self {
            Self::Obstacle(cell, id) => w
                .obstacles
                .active
                .get(&cell)
                .filter(|o| o.id == id)
                .map(|_| (usize::from(cell), s.board.center(cell))),
            Self::Operator(j) => {
                let u = &w.units[j];
                (u.hp > 0 && !u.switching()).then(|| (j, s.board.center(u.pick.cell)))
            }
            Self::Civilian(n) | Self::Foe(n) => w
                .active
                .iter()
                .enumerate()
                .find(|(_, e)| e.spawn.ordinal == n && e.hp > 0 && e.cell(s) != HIDDEN)
                .map(|(i, e)| (i, e.position)),
        }
    }
}

#[derive(Clone)]
pub(super) struct Windup {
    began: u32,
    due: u32,
    speed: Option<f32>,
    arc: Option<crate::roster::timing::Arc>,
    melee: bool,
    targets: Vec<Aim>,
    repeat: Option<u32>,
}

impl Windup {
    pub(super) fn stamp(&self, push: &mut impl FnMut(u64)) {
        push((self.began as u64) << 32 | self.due as u64);
        push(self.speed.unwrap_or_default().to_bits() as u64);
        projectile::stamp_arc(self.arc, push);
        push(self.melee as u64);
        if let Some(delay) = self.repeat {
            push(delay as u64);
        }
        push(self.targets.len() as u64);
        for target in &self.targets {
            push(target.stamp());
        }
    }

    pub(super) fn view(&self) -> serde_json::Value {
        serde_json::json!({"began":self.began,"release":self.due,"speed":self.speed,"arc":self.arc,
            "melee":self.melee,"repeat":self.repeat,"targets":self.targets.iter().map(|a|a.id()).collect::<Vec<_>>()})
    }
}

#[derive(Clone, Copy)]
struct Strike {
    origin: reinforcement::Source,
    cell: u16,
    power: i32,
    effect: Effect,
    splash: u8,
    shred: Option<crate::stage::enemy::Shred>,
}

#[derive(Clone)]
pub(super) struct Shot {
    source: Strike,
    target: Aim,
    path: projectile::Path,
    released: u32,
    fall_remaining: u32,
}

impl Shot {
    pub(super) fn stamp(&self, push: &mut impl FnMut(u64)) {
        self.source.origin.stamp(push);
        push(self.source.cell as u64);
        push(self.source.power as u64);
        push(self.source.effect as u64);
        push(self.source.splash as u64);
        push(debuffs::shred_stamp(self.source.shred));
        push(self.target.stamp());
        push(self.released as u64);
        push(self.fall_remaining as u64);
        self.path.stamp(push);
    }

    pub(super) fn view(&self) -> serde_json::Value {
        self.path.describe(
            serde_json::json!({"unit":format!("e:{}",self.source.origin.ordinal),"target":self.target.id(),
            "from":self.source.cell,"power":self.source.power,"effect":self.source.effect,"splash":self.source.splash,"shred":self.source.shred,
            "released":self.released,"fall_remaining":self.fall_remaining}),
        )
    }
}

fn timing(def: &Enemy, melee: bool) -> Option<Attack> {
    if let Some(t) = def.singer_attack().or_else(|| def.shroud_attack()) {
        return Some(t);
    }
    if let Some(t) = def
        .motion
        .and_then(|m| if melee { m.melee } else { m.ranged })
    {
        return Some(t);
    }
    if matches!(
        def.spawning,
        Some(Spawning::Drone {
            defense_down: Some(_),
            ..
        })
    ) {
        return Some(Attack {
            playback: None,
            attack: 1. / FPS as f32,
            projectile_speed: Some(5.),
            projectile_required: true,
            projectile_arc: None,
        });
    }
    if def.blocked_attack.is_some() {
        return Some(Attack {
            playback: None,
            attack: 49. / FPS as f32,
            projectile_speed: None,
            projectile_required: false,
            projectile_arc: None,
        });
    }
    let Some(NeutralRule::Guard {
        windup,
        melee_windup,
        projectile_speed,
        melee_projectile,
        ..
    }) = def.neutral
    else {
        return None;
    };
    let speed = if melee && !melee_projectile {
        None
    } else {
        projectile_speed
    };
    Some(Attack {
        playback: None,
        attack: (if melee { melee_windup } else { windup }) as f32 / FPS as f32,
        projectile_speed: speed,
        projectile_required: speed.is_some(),
        projectile_arc: None,
    })
}

impl Target {
    pub(super) fn cancel_enemy_attack(
        &mut self,
        journal: &mut Option<Vec<serde_json::Value>>,
        reason: &str,
    ) {
        if self.windup.take().is_some() {
            record!(*journal,"kind":"attack_interrupted","unit":format!("e:{}",self.spawn.ordinal),"reason":reason);
        }
    }
}

impl World {
    fn blocker_aim(&self, e: &Target) -> Option<Aim> {
        e.blocked.map(Aim::Operator).or_else(|| {
            let cell = e.obstacle?;
            self.obstacles
                .active
                .get(&cell)
                .map(|o| Aim::Obstacle(cell, o.id))
        })
    }

    fn hostile_targets(&self, s: &Stage, e: &Target, targets: &mut Vec<Aim>) {
        let def = &s.enemies[e.spawn.enemy];
        if def.civilian() {
            if let Some(foe) = self
                .active
                .iter()
                .filter(|v| {
                    v.targetable(s, self.tick)
                        && (!def.miner() || !v.air(s))
                        && v.overlaps(s, e.position, def.radius)
                })
                .min_by_key(|v| {
                    (
                        Reverse(s.enemies[v.spawn.enemy].taunt),
                        v.distance_priority(s),
                        v.spawn.ordinal,
                    )
                })
            {
                targets.push(Aim::Foe(foe.spawn.ordinal));
            }
            return;
        }
        if let Some(blocker) = self.blocker_aim(e) {
            targets.push(blocker);
        }
        let filter = def.abilities.miner_engagement.map(|m| m.targets);
        let (range, only_neutral, prefer_neutral) = match def.neutral {
            Some(NeutralRule::Guard {
                range,
                only_neutral,
                ..
            }) => (range, only_neutral, true),
            Some(NeutralRule::MinerEngagement(rule)) => {
                (def.radius, rule.targets != PatrolFilter::Ground, false)
            }
            _ => (def.radius, false, false),
        };
        if range <= 0. || (only_neutral && !self.has_civilians) {
            return;
        }
        let ground_only = matches!(def.spawning, Some(Spawning::GroundHit { .. }))
            || filter == Some(PatrolFilter::Ground);
        while targets.len() < usize::from(def.targets) {
            let mut best = None;
            if !only_neutral {
                for (j, u) in self.units.iter().enumerate() {
                    if u.hp <= 0
                        || u.switching()
                        || (ground_only && s.board.tiles[u.pick.cell as usize].no_ground_block)
                        || !u.exposed_to(s, e)
                        || self.camouflaged(s, j)
                        || targets.contains(&Aim::Operator(j))
                        || (e.position.distance2(s.board.center(u.pick.cell))
                            > (range + 0.25).powi(2)
                            && !self.originium_remote(s, e, u.pick.cell))
                    {
                        continue;
                    }
                    let defense = if def.lowest_defense_first {
                        self.defense(s, j)
                    } else {
                        0
                    };
                    let key = (
                        Reverse(defense),
                        self.operator_taunt(s, j),
                        false,
                        u.deployed,
                        true,
                        j,
                    );
                    if best.is_none_or(|(old, _)| key > old) {
                        best = Some((key, Aim::Operator(j)));
                    }
                }
                for (&cell, o) in &self.obstacles.active {
                    let target = Aim::Obstacle(cell, o.id);
                    if !o.spec.default_target()
                        || (ground_only && s.board.tiles[cell as usize].no_ground_block)
                        || targets.contains(&target)
                        || (e.position.distance2(s.board.center(cell))
                            > (range + o.spec.hit_radius).powi(2)
                            && !self.originium_remote(s, e, cell))
                    {
                        continue;
                    }
                    let defense = if def.lowest_defense_first {
                        o.spec.defense
                    } else {
                        0
                    };
                    let key = (
                        Reverse(defense),
                        o.spec.taunt,
                        false,
                        o.since,
                        false,
                        o.id as usize,
                    );
                    if best.is_none_or(|(old, _)| key > old) {
                        best = Some((key, target));
                    }
                }
            }
            if self.has_civilians {
                for c in &self.active {
                    let civilian = &s.enemies[c.spawn.enemy];
                    if !civilian.civilian()
                        || (only_neutral && !civilian.escort())
                        || (filter == Some(PatrolFilter::Miner) && !civilian.miner())
                        || c.hp <= 0
                        || c.cell(s) == HIDDEN
                        || targets.contains(&Aim::Civilian(c.spawn.ordinal))
                        || if filter.is_some() {
                            !c.overlaps(s, e.position, range)
                        } else {
                            e.position.distance2(c.position) > (range + 0.1).powi(2)
                        }
                    {
                        continue;
                    }
                    let defense = if def.lowest_defense_first {
                        c.stats.defense
                    } else {
                        0
                    };
                    let key = (
                        Reverse(defense),
                        civilian.taunt,
                        prefer_neutral && civilian.escort(),
                        c.base.saturating_add(c.spawn.tick),
                        true,
                        c.spawn.ordinal,
                    );
                    if best.is_none_or(|(old, _)| key > old) {
                        best = Some((key, Aim::Civilian(c.spawn.ordinal)));
                    }
                }
            }
            let Some((_, target)) = best else { break };
            targets.push(target);
        }
    }

    fn strike_civilian(&mut self, i: usize, source: Strike) {
        let e = &mut self.active[i];
        let def = &e.stats;
        let hit = damage(source.power, def.defense, def.res, source.effect);
        e.hp = e.hp.loss(hit);
        self.triggered.add(Flag::CivilianHit);
        record!(self.journal,"kind":"hit","unit":format!("e:{}",source.origin.ordinal),"target":format!("e:{}",e.spawn.ordinal),
            "effect":source.effect,"amount":hit,"hp":e.hp);
    }

    fn hostile_impact(
        &mut self,
        s: &Stage,
        source: Strike,
        target: Aim,
        index: usize,
    ) -> Result<()> {
        let center = match target {
            Aim::Operator(_) => {
                let center = self.units[index].pick.cell;
                if let Some(shred) = source.shred {
                    self.apply_shred(index, source.origin.ordinal, shred);
                }
                let before = self.units[index].hp;
                if self.enemy_hit(
                    s,
                    source.origin.ordinal,
                    source.cell,
                    index,
                    source.effect,
                    source.power,
                )? {
                    if self.units[index].hp < before {
                        self.ground_hit(s, source.origin, center)?;
                    }
                    self.support_hit(s, source.origin, index, source.power);
                    if let Some(winter) = s.enemies[source.origin.enemy].abilities.winter
                        && self.units[index].hp > 0
                    {
                        self.chill_operator(s, index, winter.cold);
                    }
                }
                center
            }
            Aim::Obstacle(cell, _) => {
                self.damage_obstacle(
                    s,
                    cell,
                    source.origin.ordinal,
                    source.cell,
                    source.power,
                    source.effect,
                );
                cell
            }
            Aim::Foe(_) => {
                let e = &mut self.active[index];
                let raw = if source.effect == Effect::Arts {
                    e.arts_damage(s, source.power)
                } else {
                    damage(source.power, e.defense(s), e.stats.res, source.effect)
                };
                let hit = e.incoming(s, source.cell, &self.units, self.tick, source.effect, raw);
                e.lose_hp(s, hit);
                record!(self.journal,"kind":"hit","unit":format!("e:{}",source.origin.ordinal),
                    "target":format!("e:{}",e.spawn.ordinal),"effect":source.effect,"amount":hit,"hp":e.hp);
                return Ok(());
            }
            Aim::Civilian(_) => {
                self.strike_civilian(index, source);
                self.active[index].cell(s)
            }
        };
        if source.splash == 0 {
            return Ok(());
        }
        let in_range =
            |cell| cell != HIDDEN && s.board.distance2(center, cell) <= i32::from(source.splash);
        self.hit_summons(
            s,
            source.origin.ordinal,
            source.cell,
            source.power,
            source.effect,
            0,
            in_range,
        );
        let splash = self
            .obstacles
            .active
            .iter()
            .filter_map(|(&cell, o)| {
                (o.spec.default_target() && target != Aim::Obstacle(cell, o.id) && in_range(cell))
                    .then_some(cell)
            })
            .collect::<Vec<_>>();
        for cell in splash {
            self.damage_obstacle(
                s,
                cell,
                source.origin.ordinal,
                source.cell,
                source.power,
                source.effect,
            );
        }
        for j in 0..self.units.len() {
            if self.units[j].hp > 0
                && !self.units[j].switching()
                && target != Aim::Operator(j)
                && in_range(self.units[j].pick.cell)
            {
                if self.enemy_hit(
                    s,
                    source.origin.ordinal,
                    source.cell,
                    j,
                    source.effect,
                    source.power,
                )? {
                    self.support_hit(s, source.origin, j, source.power);
                }
            }
        }
        if self.has_civilians {
            for i in 0..self.active.len() {
                let c = &self.active[i];
                if c.hp > 0
                    && s.enemies[c.spawn.enemy].civilian()
                    && target != Aim::Civilian(c.spawn.ordinal)
                    && in_range(c.cell(s))
                {
                    self.strike_civilian(i, source);
                }
            }
        }
        self.triggered.add(if source.splash == 2 {
            Flag::EnemySquare
        } else {
            Flag::EnemyCross
        });
        Ok(())
    }

    pub(super) fn advance_hostile_shots(&mut self, s: &Stage) -> Result<()> {
        let mut i = 0;
        while i < self.hostile_shots.len() {
            let shot = &self.hostile_shots[i];
            let Some((index, point)) = shot.target.location(self, s) else {
                record!(self.journal,"kind":"miss","unit":format!("e:{}",shot.source.origin.ordinal),
                    "target":shot.target.id(),"reason":"lost_target");
                self.hostile_shots.remove(i);
                continue;
            };
            if !self.hostile_shots[i].path.advance(point) {
                i += 1;
                continue;
            }
            if self.hostile_shots[i].fall_remaining > 0 {
                self.hostile_shots[i].path.jump(point);
                self.hostile_shots[i].fall_remaining -= 1;
                i += 1;
                continue;
            }
            let shot = self.hostile_shots.remove(i);
            self.hostile_impact(s, shot.source, shot.target, index)?;
        }
        Ok(())
    }

    fn release_hostile(&mut self, s: &Stage, i: usize, windup: Windup) -> Result<()> {
        let e = &self.active[i];
        let def = &s.enemies[e.spawn.enemy];
        let melee = def.blocked_attack.filter(|_| windup.melee);
        if melee.is_some() {
            self.triggered.add(Flag::BlockedSwitch);
        }
        let source = Strike {
            origin: reinforcement::Source::new(e),
            cell: e.ground_cell(s),
            power: e.power(s, melee.map_or(1., |m| m.scale)),
            effect: if melee.is_some() {
                Effect::Physical
            } else {
                e.originium_effect(s)
            },
            shred: def.abilities.shred,
            splash: if def.square_splash
                || matches!(
                    def.spawning,
                    Some(Spawning::Drone {
                        defense_down: Some(_),
                        ..
                    })
                ) {
                2
            } else {
                u8::from(def.cross_splash)
            },
        };
        let position = e.position;
        let blocking = self.blocker_aim(e);
        record!(self.journal,"kind":"release","unit":format!("e:{}",source.origin.ordinal),
            "targets":windup.targets.iter().map(|a|a.id()).collect::<Vec<_>>());
        if let Some(delay) = windup.repeat {
            let mut second = windup.clone();
            second.due = self.tick.saturating_add(delay);
            second.repeat = None;
            self.active[i].windup = Some(Box::new(second));
            self.triggered.add(Flag::DroneBurst);
            record!(self.journal,"kind":"air_repeat","unit":format!("e:{}",source.origin.ordinal),"due":self.tick.saturating_add(delay));
        }
        for target in windup.targets {
            let Some((index, end)) = target
                .location(self, s)
                .filter(|_| !windup.melee || blocking == Some(target))
            else {
                record!(self.journal,"kind":"miss","unit":format!("e:{}",source.origin.ordinal),"target":target.id(),"reason":"lost_target");
                continue;
            };
            if let Some(speed) = windup.speed {
                self.triggered.add(Flag::HostileShot);
                record!(self.journal,"kind":"projectile","unit":format!("e:{}",source.origin.ordinal),"target":target.id(),"speed":speed);
                if windup.arc.is_some() {
                    self.triggered.add(Flag::CurvedShot);
                }
                self.hostile_shots.push(Shot {
                    source,
                    target,
                    path: projectile::Path::new(position, speed, windup.arc.map(|a| (a, end))),
                    released: self.tick,
                    fall_remaining: def
                        .motion
                        .and_then(|m| m.bomb)
                        .filter(|_| def.abilities.bomb.is_some())
                        .map_or(0, |m| (m.falling_time * FPS as f32).round() as u32),
                });
            } else {
                self.hostile_impact(s, source, target, index)?;
            }
        }
        self.on_enemy_attack(s, i)
    }

    pub(super) fn hostile_tick(
        &mut self,
        s: &Stage,
        i: usize,
        targets: &mut Vec<Aim>,
    ) -> Result<()> {
        let e = &self.active[i];
        let def = &s.enemies[e.spawn.enemy];
        if e.hp <= 0
            || e.stunned_until > self.tick
            || e.approaching()
            || e.casting_heal()
            || e.drama_busy(self.tick)
            || e.originium_busy()
            || def.pure_medic()
            || e.changing_shell()
            || def.attack == 0
            || (def.untargetable && !def.civilian())
            || e.cell(s) == HIDDEN
        {
            self.active[i].cancel_enemy_attack(&mut self.journal, "inactive");
            return Ok(());
        }
        if matches!(def.spawning, Some(Spawning::Hangar { .. })) {
            self.call_defense(s, i);
        }
        let e = &self.active[i];
        if let Some(pending) = &e.windup {
            if pending.due <= self.tick {
                let windup = self.active[i].windup.take().unwrap();
                self.release_hostile(s, i, *windup)?;
            }
            return Ok(());
        }
        if e.ready > self.tick
            || (def.abilities.bomb.is_some() && e.abilities.bomb_ready > self.tick)
        {
            return Ok(());
        }
        let speed = (e.stats.attack_speed + e.infection.map_or(0., |x| x.speed)).clamp(10., 600.);
        let mut period = if e.infection.is_some() {
            crate::roster::period(def.base_attack_time, speed)?
        } else {
            e.stats.interval
        };
        // 阻挡直接进入战斗状态，只有移动中的索敌受扫描间隔限制。
        if !e.blocked() && e.next_search > self.tick {
            return Ok(());
        }
        self.triggered.add(Flag::TargetPoll);
        targets.clear();
        self.hostile_targets(s, e, targets);
        if targets.is_empty() {
            self.active[i].next_search = self.tick.saturating_add(3);
            return Ok(());
        }
        if matches!(def.spawning, Some(Spawning::Hangar { .. }))
            && let Aim::Operator(index) = targets[0]
            && self.call_strike(s, i, self.units[index].pick.cell)
        {
            return Ok(());
        }
        let e = &self.active[i];
        if def.lowest_defense_first && !e.blocked() {
            self.triggered.add(Flag::EnemyDefense);
        }
        if targets.len() > 1 {
            self.triggered.add(Flag::EnemyMulti);
        }
        if def.civilian() {
            self.triggered.add(Flag::EscortAttack);
        }
        if targets.iter().any(|t| matches!(t, Aim::Civilian(_))) {
            self.triggered.add(Flag::CivilianAim);
        }
        let melee = e.blocked() && targets.len() == 1;
        let bomb = def.abilities.bomb.is_some();
        let motion = if bomb {
            self.triggered.add(Flag::BombRun);
            def.motion.and_then(|m| m.bomb).map(|m| Attack {
                playback: None,
                attack: m.release,
                projectile_speed: Some(m.speed),
                projectile_arc: None,
                projectile_required: true,
            })
        } else {
            timing(def, melee)
        };
        if bomb && motion.is_none() {
            self.triggered.add(Flag::UnboundBomb);
        } else if motion.is_none() {
            self.triggered.add(Flag::UnboundEnemyMotion);
        }
        if motion.is_some_and(|a| a.projectile_required && a.projectile_speed.is_none()) {
            self.triggered.add(Flag::UnboundEnemyShot);
        }
        let delay = motion.map_or(0, |t| {
            if bomb {
                (t.attack * FPS as f32).round() as u32
            } else {
                playback::release(
                    t.attack,
                    t.playback,
                    def.base_attack_time,
                    speed,
                    &mut period,
                    &mut self.triggered,
                )
            }
        });
        let pending = Windup {
            began: self.tick,
            due: self.tick.saturating_add(delay),
            speed: motion.and_then(|a| a.projectile_speed),
            arc: motion.and_then(|a| a.projectile_arc),
            melee,
            targets: std::mem::take(targets),
            repeat: matches!(
                def.spawning,
                Some(Spawning::Drone {
                    defense_down: Some(_),
                    ..
                })
            )
            .then(|| (0.2 * FPS as f32 * 100. / speed).round().max(1.) as u32),
        };
        let actor = &mut self.active[i];
        if bomb {
            actor.abilities.bomb_ready = NEVER;
            let duration = def
                .motion
                .and_then(|m| m.bomb)
                .map_or(1, |m| (m.duration * FPS as f32).round() as u32);
            actor.abilities.accelerate_at = self.tick.saturating_add(duration.max(1));
            actor.ready = NEVER;
            record!(self.journal,"kind":"bomb_run","unit":format!("e:{}",actor.spawn.ordinal),
                    "release":pending.due,"accelerate_at":actor.abilities.accelerate_at);
        } else {
            actor.ready = self.tick.saturating_add(period);
        }
        self.triggered.add(Flag::Retaliation);
        if delay > 0 {
            self.triggered.add(Flag::HostileWindup);
            record!(self.journal,"kind":"windup","unit":format!("e:{}",actor.spawn.ordinal),"release":pending.due,
                    "targets":pending.targets.iter().map(|a|a.id()).collect::<Vec<_>>());
            actor.windup = Some(Box::new(pending));
        } else {
            self.release_hostile(s, i, pending)?;
        }
        Ok(())
    }
}
