use super::*;
use crate::roster::{
    Operator,
    deploy_talents::{BlockBonus, Fragile},
};
use frames::Flag;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Weakness {
    pub source: usize,
    pub arts: bool,
    pub until: u32,
    pub scale: f32,
}

impl Weakness {
    pub fn stamp(self, mut push: impl FnMut(u64)) {
        push((self.source as u64) << 1 | u64::from(self.arts));
        push(u64::from(self.until) << 32 | u64::from(self.scale.to_bits()));
    }
}

impl Unit {
    pub(super) fn battle_bonus(&self, op: &Operator) -> BlockBonus {
        let talent = op.traits.deploy;
        let mut bonus = if self.used > 0 {
            talent.blocking
        } else {
            talent.free
        };
        bonus.attack += self.melee_bonus.0;
        bonus.defense += self.melee_bonus.1;
        bonus
    }
    fn in_window(&self, tick: u32, duration: u32) -> bool {
        self.hp > 0 && tick < self.deployed.saturating_add(duration)
    }
}

impl Target {
    pub(super) fn weaken_damage(&mut self, effect: Weakness) {
        if let Some(old) = self
            .weaknesses
            .iter_mut()
            .find(|v| v.source == effect.source && v.arts == effect.arts && v.scale == effect.scale)
        {
            old.until = old.until.max(effect.until);
        } else {
            self.weaknesses.push(effect);
        }
    }

    pub(super) fn incoming(
        &self,
        s: &Stage,
        source: u16,
        units: &[Unit],
        t: u32,
        effect: Effect,
        damage: Hp,
    ) -> Hp {
        let arts = effect == Effect::Arts;
        let damage = if s.board.highland.is_some() {
            damage.scaled(s.board.layer_damage(source, self.ground_cell(s)))
        } else {
            damage
        };
        let mut fragile = 1f32;
        let mut magic = 1f32;
        for w in &self.weaknesses {
            if w.until <= t {
                continue;
            }
            if w.arts {
                magic = magic.max(w.scale);
            } else {
                fragile = fragile.max(w.scale);
            }
        }
        let cell = self.cell(s);
        if cell != HIDDEN {
            let air = self.air(s);
            let def = &s.enemies[self.spawn.enemy];
            for u in units.iter().filter(|u| u.hp > 0 && u.mask.has(cell)) {
                let a = s.ops[u.pick.op].traits.deploy;
                let value = match a.fragile {
                    Some(Fragile::LowHp { threshold, scale })
                        if self.hp.as_f32() < threshold * self.stats.max_hp as f32 =>
                    {
                        scale
                    }
                    Some(Fragile::Blocked(scale)) if self.blocked() => scale,
                    Some(Fragile::Normal(scale)) if def.level_type == Some(0) => scale,
                    _ => 1.,
                };
                fragile = fragile.max(value);
                if air {
                    if let Some((duration, _, scale)) = a.air_aura
                        && u.in_window(t, duration)
                    {
                        fragile = fragile.max(scale);
                    }
                    magic = magic.max(a.air_arts_fragile);
                }
                if arts
                    && let Some((duration, _, scale)) = a.element_aura
                    && u.in_window(t, duration)
                {
                    magic = magic.max(scale);
                }
            }
        }
        self.single_damage(s, damage.scaled(fragile * if arts { magic } else { 1. }))
    }

    pub(super) fn element_scale(&self, s: &Stage, units: &[Unit], tick: u32) -> f32 {
        let cell = self.cell(s);
        if cell == HIDDEN {
            return 1.;
        }
        units
            .iter()
            .filter_map(|u| {
                let (duration, _, scale) = s.ops[u.pick.op].traits.deploy.element_aura?;
                (u.in_window(tick, duration) && u.mask.has(cell)).then_some(scale)
            })
            .fold(1., f32::max)
    }
}

impl World {
    pub(super) fn operator_taunt(&self, s: &Stage, j: usize) -> i32 {
        let u = &self.units[j];
        let op = &s.ops[u.pick.op];
        let mut taunt = op.taunt;
        if op.position == 2 {
            for source in &self.units {
                if let Some((duration, delta, _)) = s.ops[source.pick.op].traits.deploy.air_aura
                    && source.in_window(self.tick, duration)
                    && source.mask.has(u.pick.cell)
                {
                    taunt = taunt.saturating_add(delta);
                }
            }
        }
        taunt
    }

    pub(super) fn refresh_melee(&mut self, s: &Stage) {
        let mut bonus = (0f32, 0f32);
        for source in &self.units {
            if let Some((duration, atk, def)) = s.ops[source.pick.op].traits.deploy.melee
                && source.in_window(self.tick, duration)
            {
                bonus.0 += atk;
                bonus.1 += def;
            }
        }
        for u in &mut self.units {
            if u.hp > 0 && s.ops[u.pick.op].position == 1 {
                u.melee_bonus = bonus;
            }
        }
    }

    pub(super) fn enter_talents(&mut self, s: &Stage, index: usize) {
        let op = &s.ops[self.units[index].pick.op];
        let a = op.traits.deploy;
        if a.melee.is_some() {
            self.triggered.add(Flag::MeleeBuff);
        }
        if a.air_aura.is_some() {
            self.triggered.add(Flag::AirAura);
        }
        if a.element_aura.is_some() {
            self.triggered.add(Flag::ElementAura);
        }
        if a.fragile.is_some() || a.air_arts_fragile > 0. {
            self.triggered.add(Flag::FragileAura);
        }
        if a.minimum_damage > 0. {
            self.triggered.add(Flag::DamageFloor);
        }
        if [a.free, a.blocking]
            .iter()
            .any(|b| b.speed != 0. || b.attack != 0. || b.defense != 0.)
        {
            self.triggered.add(Flag::BlockBonus);
        }
        self.refresh_melee(s);
        if a.idle_hp > 0. || a.idle_regen > 0. {
            self.triggered.add(Flag::IdleBonus);
            self.refresh_bonuses(s, index);
        }
        if a.heal <= 0 {
            return;
        }
        self.triggered.add(Flag::DeployHeal);
        for (j, u) in self.units.iter_mut().enumerate() {
            if u.hp <= 0 || u.hp >= u.max_hp || s.ops[u.pick.op].traits.unhealable {
                continue;
            }
            let before = u.hp;
            u.hp = u.hp.heal(a.heal, u.max_hp);
            record!(self.journal,"kind":"deploy_heal","unit":format!("a:{index}"),"target":format!("a:{j}"),"amount":u.hp-before,"hp":u.hp);
        }
    }

    pub(super) fn timed_talents(&mut self, s: &Stage) -> Result<()> {
        for j in 0..self.units.len() {
            let u = &self.units[j];
            if u.hp <= 0 {
                continue;
            }
            let op = &s.ops[u.pick.op];
            let talent = op.traits.deploy;
            if talent
                .melee
                .is_some_and(|(duration, _, _)| u.deployed.saturating_add(duration) == self.tick)
            {
                self.refresh_melee(s);
                continue;
            }
            let Some(blast) = talent.blast else { continue };
            if self.tick != u.deployed.saturating_add(blast.delay) {
                continue;
            }
            self.triggered.add(Flag::DeployBlast);
            let atk = op.attack as f32
                * (1.
                    + op.talents.attack_ratio(
                        u.attack_bonus
                            + u.battle_bonus(op).attack
                            + u.song.attack_ratio
                            + u.infection.map_or(0., |v| v.attack),
                    ))
                + u.song.attack as f32;
            let power = (atk * blast.power).round() as i32;
            for e in &mut self.active {
                let cell = e.cell(s);
                let def = &s.enemies[e.spawn.enemy];
                if e.hp <= 0
                    || cell == HIDDEN
                    || def.untargetable
                    || cell == u.pick.cell
                    || !u.mask.has(cell)
                {
                    continue;
                }
                if !e.accepts_hit(
                    s,
                    self.tick,
                    j,
                    Effect::Physical,
                    &mut self.rng,
                    &mut self.triggered,
                    &mut self.journal,
                )? {
                    continue;
                }
                let raw = damage(power, e.defense(s), e.stats.res, Effect::Physical);
                let amount = e.incoming(
                    s,
                    u.pick.cell,
                    &self.units,
                    self.tick,
                    Effect::Physical,
                    raw,
                );
                e.lose_hp(s, amount);
                let until = self.tick.saturating_add(blast.duration);
                if e.hp > 0 {
                    e.weaken_damage(Weakness {
                        source: j,
                        arts: false,
                        until,
                        scale: blast.scale,
                    });
                }
                record!(self.journal,"kind":"deploy_blast","unit":format!("a:{j}"),"target":format!("e:{}",e.spawn.ordinal),"amount":amount,"hp":e.hp,"scale":blast.scale,"until":until);
            }
            self.triggered.add(Flag::ForcedExit);
            self.withdrawn += 1;
            record!(self.journal,"kind":"forced_withdraw","unit":format!("a:{j}"),"cost":0,"dp":self.dp);
            self.remove_operator(s, j);
        }
        Ok(())
    }
}
