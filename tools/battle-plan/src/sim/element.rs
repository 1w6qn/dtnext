use super::*;
use frames::Flag;

#[derive(Default, Clone, Copy, Serialize)]
pub(super) struct Necrosis {
    loss: f32,
    start: u32,
    until: u32,
    next: u32,
    pub weakness: f32,
}

impl Necrosis {
    pub fn stamp(&self, mut push: impl FnMut(u64)) {
        if self.loss != 0. || self.until != 0 {
            push((self.loss.to_bits() as u64) << 32 | self.weakness.to_bits() as u64);
            push((self.start as u64) << 32 | self.until as u64);
            push(self.next as u64);
        }
    }
    pub fn bursting(self) -> bool {
        self.until != 0
    }
}

fn mitigated(value: f32, resistance: f32) -> f32 {
    value * (1. - resistance * 0.01).max(0.05)
}

impl Target {
    fn element_damage(&mut self, s: &Stage, power: f32) -> Hp {
        let value = mitigated(power, s.enemies[self.spawn.enemy].element_resistance);
        let amount = self.single_damage(s, Hp::from(1).scaled(value));
        self.lose_hp(s, amount);
        amount
    }
    pub(super) fn necrosis_tick(
        &mut self,
        s: &Stage,
        units: &[Unit],
        t: u32,
        events: &mut Option<Vec<serde_json::Value>>,
    ) {
        if !self.necrosis.bursting() || self.hp <= 0 {
            return;
        }
        let until = self.necrosis.until;
        if t >= self.necrosis.next && t <= until {
            let amount = self.element_damage(s, 800. * self.element_scale(s, units, t));
            self.necrosis.weakness =
                0.5 * ((until - t) as f32 / (until - self.necrosis.start) as f32);
            self.necrosis.next = t.saturating_add(FPS);
            record!(*events,"kind":"necrosis_tick","unit":format!("e:{}",self.spawn.ordinal),"hp":self.hp,"amount":amount,"weakness":self.necrosis.weakness);
        }
        if t >= until {
            self.necrosis = Necrosis::default();
            record!(*events,"kind":"necrosis_end","unit":format!("e:{}",self.spawn.ordinal));
        }
    }
}

impl World {
    pub(super) fn apply_necrosis(
        &mut self,
        s: &Stage,
        source: usize,
        idx: usize,
        arts: Hp,
        additional: f32,
    ) -> Result<()> {
        let op = &s.ops[self.units[source].pick.op];
        let e = &mut self.active[idx];
        let ratio = op.traits.necrosis_ratio;
        let fixed = op
            .traits
            .deploy
            .element_aura
            .filter(|&(duration, _, _)| {
                self.tick < self.units[source].deployed.saturating_add(duration)
            })
            .map_or(0., |(_, power, _)| power);
        if e.hp <= 0 || (fixed <= 0. && ratio <= 0. && additional <= 0.) {
            return Ok(());
        }
        let def = &s.enemies[e.spawn.enemy];
        if def.element_immune {
            self.triggered.add(Flag::ElementImmune);
            record!(self.journal,"kind":"element_immune","unit":format!("e:{}",e.spawn.ordinal));
            return Ok(());
        }
        if e.necrosis.bursting() {
            if additional > 0. {
                self.triggered.add(Flag::ElementDamage);
                let amount =
                    e.element_damage(s, additional * e.element_scale(s, &self.units, self.tick));
                record!(self.journal,"kind":"element_damage","unit":format!("a:{source}"),"target":format!("e:{}",e.spawn.ordinal),"amount":amount,"hp":e.hp);
            }
            return Ok(());
        }
        if ratio == 0. && fixed == 0. {
            return Ok(());
        }
        let max = match def.level_type {
            Some(0 | 1) => 1000.,
            Some(2) => 2000.,
            _ => bail!("unknown_necrosis_limit:{}", def.id),
        };
        self.triggered.add(Flag::Necrosis);
        let amount = mitigated(arts.as_f32() * ratio + fixed, def.damage_resistance);
        e.necrosis.loss = (e.necrosis.loss + amount).min(max);
        record!(self.journal,"kind":"necrosis","unit":format!("a:{source}"),"target":format!("e:{}",e.spawn.ordinal),"amount":amount,"remaining":max-e.necrosis.loss);
        if e.necrosis.loss >= max {
            ensure!(def.ep_recovery > 0., "unknown_necrosis_recovery:{}", def.id);
            let duration = ((s.necrosis_duration as f32 / def.ep_recovery).round() as u32).max(1);
            e.necrosis.start = self.tick;
            e.necrosis.until = self.tick.saturating_add(duration);
            e.necrosis.next = self.tick.saturating_add(FPS);
            e.necrosis.weakness = 0.5;
            self.triggered.add(Flag::NecrosisBurst);
            record!(self.journal,"kind":"necrosis_burst","unit":format!("e:{}",e.spawn.ordinal),"until":e.necrosis.until);
        }
        Ok(())
    }
}
