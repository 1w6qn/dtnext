use super::*;
use frames::Flag;

#[derive(Default, Clone, Copy, Serialize)]
pub(super) struct Chill {
    pub cold_until: u32,
    pub frozen_until: u32,
}

impl Chill {
    pub fn stamp(self) -> u64 {
        (self.cold_until as u64) << 32 | self.frozen_until as u64
    }
    pub fn apply(&mut self, t: u32, duration: u32, flags: &mut frames::Triggered) {
        flags.add(Flag::Cold);
        let until = t.saturating_add(duration);
        if t < self.cold_until || t < self.frozen_until {
            flags.add(Flag::Frozen);
            self.frozen_until = self.frozen_until.max(until);
        } else {
            self.cold_until = until;
        }
    }
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Explosion {
    pub due: u32,
    pub source: usize,
    pub position: [f32; 2],
    pub power: i32,
    pub radius: f32,
    pub cold: u32,
}

impl Explosion {
    pub fn stamp(&self, mut push: impl FnMut(u64)) {
        push((self.due as u64) << 32 | self.source as u64);
        push((self.position[0].to_bits() as u64) << 32 | self.position[1].to_bits() as u64);
        push((self.power as u64) << 32 | self.cold as u64);
        push(self.radius.to_bits() as u64);
    }
}

impl World {
    pub(super) fn chill_operator(&mut self, s: &Stage, j: usize, cold: u32) {
        let u = &mut self.units[j];
        let duration = if u.status_resist(&s.ops[u.pick.op], self.tick) {
            self.triggered.add(Flag::Resistance);
            cold.div_ceil(2)
        } else {
            cold
        };
        u.chill.apply(self.tick, duration, &mut self.triggered);
        record!(self.journal,"kind":"enemy_cold","unit":format!("a:{j}"),"effect":u.chill);
    }
    pub(super) fn resolve_explosions(&mut self, s: &Stage) -> Result<()> {
        while self.explosions.first().is_some_and(|e| e.due <= self.tick) {
            let blast = self.explosions.remove(0);
            let center = Point {
                row: blast.position[0],
                col: blast.position[1],
            };
            let hits =
                |cell| center.distance2(s.board.center(cell)) <= (blast.radius + 0.25).powi(2);
            record!(self.journal,"kind":"enemy_boom","unit":format!("e:{}",blast.source),"position":blast.position,"radius":blast.radius);
            let origin = center.cell(&s.board).unwrap_or(HIDDEN);
            self.hit_summons(
                s,
                blast.source,
                origin,
                blast.power,
                Effect::Physical,
                blast.cold,
                hits,
            );
            for j in 0..self.units.len() {
                let u = &self.units[j];
                if u.hp <= 0 || !hits(u.pick.cell) {
                    continue;
                }
                let landed =
                    self.enemy_hit(s, blast.source, origin, j, Effect::Physical, blast.power)?;
                let u = &mut self.units[j];
                if !landed || u.hp <= 0 || blast.cold == 0 {
                    continue;
                }
                self.chill_operator(s, j, blast.cold);
            }
        }
        Ok(())
    }
}
