use super::*;
use crate::stage::enemy::{Abilities, Drama};
use frames::Flag;

#[derive(Clone, Serialize)]
#[serde(rename_all = "snake_case")]
enum Spell {
    IceBurst,
    ArcticBlast(usize),
    IceShield(Vec<u16>),
    DragonFire(usize),
    DanceFire,
}

#[derive(Clone, Serialize)]
struct Cast {
    impact: u32,
    spell: Spell,
}

#[derive(Clone, Serialize)]
pub(super) struct State {
    start: u32,
    next: [u32; 2],
    busy_until: u32,
    invincible_until: u32,
    cast: Option<Cast>,
    half: bool,
    burn: Option<(usize, usize)>,
}

impl State {
    fn new(start: u32) -> Self {
        Self {
            start,
            next: [NEVER; 2],
            busy_until: 0,
            invincible_until: 0,
            cast: None,
            half: false,
            burn: None,
        }
    }

    pub(super) fn spawn(a: &Abilities, t: u32, revived: bool) -> Option<Box<Self>> {
        let role = a.cast_profile(revived)?;
        let mut state = Self::new(t);
        if let Drama::Talulah { dragon, dance, .. } = role {
            state.next = [dragon.initial, dance.initial].map(|n| t.saturating_add(n));
        }
        if revived && let Some(winter) = a.winter {
            state.invincible_until = t.saturating_add(winter.invincible);
        }
        Some(Box::new(state))
    }

    pub(super) fn stamp(&self, push: &mut impl FnMut(u64)) {
        push(u64::from(self.start) << 32 | u64::from(self.busy_until));
        push(u64::from(self.next[0]) << 32 | u64::from(self.next[1]));
        push(u64::from(self.half) | u64::from(self.invincible_until) << 32);
        if let Some((owner, kind)) = self.burn {
            push((owner as u64) << 32 | kind as u64);
        }
        if let Some(cast) = &self.cast {
            push(u64::from(cast.impact));
            match &cast.spell {
                Spell::IceBurst => push(1),
                Spell::IceShield(cells) => {
                    push(2);
                    push(cells.len() as u64);
                    for &cell in cells {
                        push(u64::from(cell));
                    }
                }
                Spell::DragonFire(target) => push(3 | (*target as u64) << 32),
                Spell::DanceFire => push(4),
                Spell::ArcticBlast(target) => push(5 | (*target as u64) << 32),
            }
        }
    }
}

impl Target {
    pub(super) fn winter_protected(&self) -> bool {
        self.drama
            .as_ref()
            .is_some_and(|state| state.invincible_until != 0)
    }
    pub(super) fn end_winter_protection(&mut self, t: u32) -> bool {
        if let Some(state) = self.drama.as_mut()
            && state.invincible_until != 0
            && state.invincible_until <= t
        {
            state.invincible_until = 0;
            true
        } else {
            false
        }
    }

    pub(super) fn drama_busy(&self, tick: u32) -> bool {
        self.drama
            .as_ref()
            .is_some_and(|state| tick < state.busy_until)
    }
}

impl World {
    fn drama_cast(&mut self, i: usize, spell: Spell, windup: u32, duration: u32, cooldown: u32) {
        let t = self.tick;
        let e = &mut self.active[i];
        let state = e.drama.as_mut().unwrap();
        let next = t.saturating_add(cooldown);
        match spell {
            Spell::DragonFire(_) => state.next[0] = next,
            Spell::DanceFire => state.next[1] = next,
            Spell::IceShield(_) => e.abilities.next_seal = next,
            Spell::IceBurst | Spell::ArcticBlast(_) => e.abilities.next_blast = next,
        }
        state.busy_until = t.saturating_add(duration);
        let impact = t.saturating_add(windup);
        record!(self.journal,"kind":"enemy_cast","unit":format!("e:{}",e.spawn.ordinal),
            "spell":spell,"impact":impact,"until":state.busy_until);
        state.cast = Some(Cast { impact, spell });
    }

    // DragonFire 在起手时锁定仇恨最高的未灼烧目标。DanceFire 在出手前重新选取。
    fn fire_target(&self, s: &Stage, i: usize, radius: f32, dragon: bool) -> Option<usize> {
        let point = self.active[i].position;
        let available = self.active.iter().enumerate().filter(|(_, e)| {
            s.enemies[e.spawn.enemy].civilian()
                && e.hp > 0
                && e.cell(s) != HIDDEN
                && (!dragon || e.drama.is_none())
                && e.overlaps(s, point, radius)
        });
        if dragon {
            available
                .max_by_key(|(_, e)| {
                    (
                        s.enemies[e.spawn.enemy].taunt,
                        e.base.saturating_add(e.spawn.tick),
                        e.spawn.ordinal,
                    )
                })
                .map(|(j, _)| j)
        } else {
            available.map(|(j, _)| j).next()
        }
    }

    fn drama_impact(&mut self, s: &Stage, i: usize, rule: Drama, spell: Spell) -> Result<()> {
        let e = &self.active[i];
        let source = e.spawn.ordinal;
        let kind = e.spawn.enemy;
        let p = e.position;
        match (rule, spell) {
            (Drama::Frost { burst, .. }, Spell::IceBurst) => {
                self.triggered.add(Flag::IceBurst);
                let hits =
                    |cell| p.distance2(s.board.center(cell)) <= (burst.radius + 0.25).powi(2);
                record!(self.journal,"kind":"ice_burst","unit":format!("e:{source}"),"radius":burst.radius);
                self.hit_summons(
                    s,
                    source,
                    e.ground_cell(s),
                    e.power(s, burst.scale),
                    Effect::Arts,
                    burst.cold,
                    hits,
                );
                for j in 0..self.units.len() {
                    let u = &self.units[j];
                    if u.hp <= 0 || !hits(u.pick.cell) {
                        continue;
                    }
                    let scale = if u.chill.frozen_until > self.tick {
                        burst.frozen_scale
                    } else {
                        burst.scale
                    };
                    if self.hurt(s, i, j, Effect::Arts, scale)? && self.units[j].hp > 0 {
                        self.chill_operator(s, j, burst.cold);
                    }
                }
            }
            (Drama::Arctic { blast, .. }, Spell::ArcticBlast(primary)) => {
                self.blast(s, i, blast, primary)?
            }
            (Drama::Frost { .. } | Drama::Arctic { .. }, Spell::IceShield(cells)) => {
                self.apply_seal(s, i, cells)
            }
            (Drama::Talulah { .. }, Spell::DragonFire(target)) => {
                if let Some(v) = self
                    .active
                    .iter_mut()
                    .find(|v| v.spawn.ordinal == target && v.hp > 0 && v.cell(s) != HIDDEN)
                {
                    self.triggered.add(Flag::DramaFire);
                    v.drama = Some(Box::new(State {
                        burn: Some((source, kind)),
                        ..State::new(self.tick)
                    }));
                    record!(self.journal,"kind":"dragon_fire","unit":format!("e:{source}"),"target":format!("e:{target}"));
                }
            }
            (Drama::Talulah { dance, .. }, Spell::DanceFire) => {
                if let Some(j) = self.fire_target(s, i, dance.radius, false) {
                    self.triggered.add(Flag::DramaDance);
                    self.triggered.add(Flag::CivilianHit);
                    let atk = e.power(s, dance.scale);
                    let v = &mut self.active[j];
                    let hit = damage(atk, v.stats.defense, v.stats.res, Effect::Arts);
                    v.lose_hp(s, hit);
                    record!(self.journal,"kind":"dance_fire","unit":format!("e:{source}"),"target":format!("e:{}",v.spawn.ordinal),"amount":hit,"hp":v.hp);
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn dragon_burn(&mut self, s: &Stage, i: usize, source: usize, kind: usize, elapsed: u32) {
        let Some(Drama::Talulah { dragon, .. }) = s.enemies[kind].abilities.drama else {
            unreachable!()
        };
        let e = &mut self.active[i];
        if elapsed >= dragon.duration {
            e.drama = None;
        } else if health::periodic(elapsed, 1.) {
            // BleedingDamagePerSec 先按触发间隔增加计时，再计算比例。第 15 跳达到上限。
            let damage = Hp::ramp(
                dragon.base_damage,
                dragon.add_damage,
                elapsed / FPS * FPS,
                dragon.ramp,
            );
            self.triggered.add(Flag::CivilianHit);
            e.lose_hp(s, damage);
            record!(self.journal,"kind":"dragon_fire_damage","unit":format!("e:{source}"),"target":format!("e:{}",e.spawn.ordinal),"amount":damage,"hp":e.hp);
        }
    }

    pub(super) fn drama_tick(&mut self, s: &Stage, i: usize) -> Result<()> {
        let t = self.tick;
        let e = &mut self.active[i];
        if e.hp <= 0 || e.pending_born.is_some() {
            return Ok(());
        }
        let state = e.drama.as_mut().unwrap();
        let elapsed = t.saturating_sub(state.start);
        if let Some((source, kind)) = state.burn {
            self.dragon_burn(s, i, source, kind, elapsed);
            return Ok(());
        }
        let rule = s.enemies[e.spawn.enemy]
            .abilities
            .cast_profile(e.abilities.revived)
            .unwrap();
        match rule {
            Drama::Frost {
                blood: Some(damage),
                ..
            } if health::periodic(elapsed, 1.) => {
                self.triggered.add(Flag::DramaBlood);
                e.hp = e.hp.loss(damage);
                record!(self.journal,"kind":"blood","unit":format!("e:{}",e.spawn.ordinal),"amount":damage,"hp":e.hp);
                if e.hp <= 0 {
                    return Ok(());
                }
            }
            Drama::Talulah {
                half_def,
                half_res,
                dragon,
                dance,
                ..
            } if !state.half && e.hp.times(2) <= e.stats.max_hp => {
                state.half = true;
                state.cast = None;
                state.busy_until = t;
                state.next = [
                    t.saturating_add(dragon.initial),
                    t.saturating_add(dance.initial),
                ];
                e.stats.defense =
                    (e.stats.defense as f32 * (1. + half_def)).round_ties_even() as i32;
                e.stats.res = (e.stats.res as f32 * (1. + half_res)).round_ties_even() as i32;
                self.triggered.add(Flag::DramaHalf);
                record!(self.journal,"kind":"drama_half","unit":format!("e:{}",e.spawn.ordinal),"defense":e.stats.defense,"res":e.stats.res);
            }
            Drama::Priestess {
                first,
                interval,
                count,
            } => {
                if elapsed < ((first + interval * count as f32) * FPS as f32) as u32
                    && health::periodic_from(elapsed, first, interval)
                {
                    self.triggered.add(Flag::PriestessEffect);
                    record!(self.journal,"kind":"priestess_effect","unit":format!("e:{}",e.spawn.ordinal));
                }
                return Ok(());
            }
            _ => {}
        }
        if state.cast.as_ref().is_some_and(|c| c.impact <= t) {
            let cast = state.cast.take().unwrap();
            return self.drama_impact(s, i, rule, cast.spell);
        }
        let [first, second] = if matches!(rule, Drama::Frost { .. } | Drama::Arctic { .. }) {
            if e.windup.is_some() || e.ready > t {
                return Ok(());
            }
            [e.abilities.next_blast, e.abilities.next_seal]
        } else {
            state.next
        };
        if state.busy_until > t
            || t < first.min(second)
            || e.stunned_until > t
            || e.cell(s) == HIDDEN
        {
            return Ok(());
        }
        match rule {
            Drama::Arctic { blast, shield } => {
                let primary = if t >= first {
                    self.blast_target(s, i, blast)
                } else {
                    None
                };
                if t >= second && (primary.is_none() || shield.priority > blast.priority) {
                    let selected = self.seal_cells(s, i, shield)?;
                    if !selected.is_empty() {
                        self.drama_cast(i, Spell::IceShield(selected), 55, 90, shield.cooldown);
                        return Ok(());
                    }
                }
                if let Some(target) = primary {
                    // 固定前摇 .933 秒，原地弹体的 .1 秒寿命在第 4 个逻辑步才满足 >=。
                    self.drama_cast(i, Spell::ArcticBlast(target), 28 + 4, 48, blast.cooldown);
                }
            }
            Drama::Frost {
                burst,
                shield,
                shield_cast,
                shield_windup,
                ..
            } => {
                let point = e.position;
                let ice = t >= first
                    && self.units.iter().any(|u| {
                        u.hp > 0
                            && point.distance2(s.board.center(u.pick.cell))
                                <= (burst.radius + 0.25).powi(2)
                    });
                if t >= second && (!ice || shield.priority > burst.priority) {
                    let selected = self.seal_cells(s, i, shield)?;
                    if !selected.is_empty() {
                        self.drama_cast(
                            i,
                            Spell::IceShield(selected),
                            shield_windup,
                            shield_cast,
                            shield.cooldown,
                        );
                        return Ok(());
                    }
                }
                if ice {
                    self.drama_cast(i, Spell::IceBurst, burst.windup, burst.cast, burst.cooldown);
                }
            }
            Drama::Talulah { dragon, dance, .. } => {
                if t >= first
                    && let Some(j) = self.fire_target(s, i, dragon.radius, true)
                {
                    let target = self.active[j].spawn.ordinal;
                    self.triggered.add(Flag::CivilianAim);
                    self.drama_cast(
                        i,
                        Spell::DragonFire(target),
                        dragon.windup,
                        dragon.cast,
                        dragon.cooldown,
                    );
                } else if t >= second && self.fire_target(s, i, dance.radius, false).is_some() {
                    self.triggered.add(Flag::CivilianAim);
                    self.drama_cast(
                        i,
                        Spell::DanceFire,
                        dance.windup,
                        dance.cast,
                        dance.cooldown,
                    );
                }
            }
            Drama::Priestess { .. } => unreachable!(),
        }
        Ok(())
    }
}
