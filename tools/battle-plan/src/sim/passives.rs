use super::*;
use crate::roster::{HealingOverTime, Operator};
use frames::Flag;

#[derive(Clone, Serialize)]
pub(super) struct Healing {
    source: usize,
    power: i32,
    scale: f32,
    stacks: u8,
    next: u32,
    until: u32,
}

impl Healing {
    pub(super) fn stamp(&self, mut push: impl FnMut(u64)) {
        push(self.source as u64);
        push(self.power as u64);
        push(u64::from(self.scale.to_bits()));
        push(u64::from(self.stacks));
        push(u64::from(self.next));
        push(u64::from(self.until));
    }
}

impl Unit {
    pub(super) fn add_healing(
        &mut self,
        source: usize,
        talent: HealingOverTime,
        power: i32,
        tick: u32,
    ) {
        let until = tick.saturating_add(talent.duration);
        if let Some(effect) = self.healing.iter_mut().find(|e| e.source == source) {
            effect.stacks = effect.stacks.saturating_add(1).min(talent.stacks);
            effect.power = power;
            effect.until = until;
        } else {
            self.healing.push(Healing {
                source,
                power,
                scale: talent.scale,
                stacks: 1,
                next: tick.saturating_add(FPS),
                until,
            });
        }
    }

    pub(super) fn training(&self, op: &Operator, tick: u32) -> (f32, f32) {
        let Some(t) = op.traits.training else {
            return (0., 0.);
        };
        let elapsed = tick.saturating_sub(self.deployed);
        (
            if elapsed >= t.attack_after {
                t.attack
            } else {
                0.
            },
            if elapsed >= t.speed_after {
                t.speed
            } else {
                0.
            },
        )
    }

    pub(super) fn status_resist(&self, op: &Operator, tick: u32) -> bool {
        op.traits
            .training
            .is_some_and(|t| tick.saturating_sub(self.deployed) >= t.resist_after)
    }
}

impl World {
    pub(super) fn health_aura(&self, s: &Stage, target: usize) -> f32 {
        let cell = self.units[target].pick.cell;
        self.units
            .iter()
            .filter(|u| u.hp > 0 && u.mask.has(cell))
            .filter_map(|u| s.ops[u.pick.op].traits.health_aura.map(|(hp, _)| hp))
            .sum()
    }

    pub(super) fn refresh_health_auras(&mut self, s: &Stage) {
        if !self
            .units
            .iter()
            .any(|u| s.ops[u.pick.op].traits.health_aura.is_some())
        {
            return;
        }
        for i in 0..self.units.len() {
            if self.units[i].hp == 0 {
                continue;
            }
            let before = self.units[i].max_hp;
            self.refresh_bonuses(s, i);
            let unit = &self.units[i];
            if before != unit.max_hp {
                self.triggered.add(Flag::HealthAura);
                record!(self.journal, "kind":"health_aura", "target":format!("a:{i}"),
                    "old_max_hp":before, "max_hp":unit.max_hp, "hp":unit.hp);
            }
        }
    }

    pub(super) fn healing_tick(&mut self, s: &Stage) {
        let tick = self.tick;
        for (i, unit) in self.units.iter_mut().enumerate() {
            if unit.hp == 0 {
                continue;
            }
            let op = &s.ops[unit.pick.op];
            if let Some(t) = op.traits.training
                && [t.resist_after, t.attack_after, t.speed_after]
                    .contains(&tick.saturating_sub(unit.deployed))
            {
                self.triggered.add(Flag::Training);
                let (attack, speed) = unit.training(op, tick);
                record!(self.journal, "kind":"training", "unit":format!("a:{i}"),
                    "resist":unit.status_resist(op, tick), "attack":attack, "speed":speed);
            }
            if unit.healing.is_empty() {
                continue;
            }
            for effect in &mut unit.healing {
                if tick == effect.next && tick <= effect.until {
                    self.triggered.add(Flag::HealingOverTime);
                    let before = unit.hp;
                    let value = effect.power as f32 * effect.scale * f32::from(effect.stacks);
                    unit.hp = before.heal(Hp::from(1).scaled(value), unit.max_hp);
                    effect.next = tick.saturating_add(FPS);
                    record!(self.journal, "kind":"healing_over_time", "unit":format!("a:{}",effect.source),
                        "target":format!("a:{i}"), "stacks":effect.stacks, "amount":unit.hp-before, "hp":unit.hp);
                }
                if tick == effect.until {
                    record!(self.journal, "kind":"healing_over_time_end",
                        "unit":format!("a:{}",effect.source), "target":format!("a:{i}"));
                }
            }
            unit.healing.retain(|effect| tick < effect.until);
        }
    }
}
