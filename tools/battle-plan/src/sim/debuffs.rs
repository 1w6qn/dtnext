use super::*;
use crate::stage::enemy::Shred;
use frames::Flag;

#[derive(Clone, Copy, Default, Serialize)]
struct Stack {
    first: i32,
    count: u32,
}

impl Stack {
    fn apply(&mut self, amount: i32) {
        if self.count == 0 {
            self.first = amount;
        }
        self.count += 1;
    }

    fn delta(&self) -> f32 {
        self.first as f32 * self.count as f32
    }
}

#[derive(Clone, Default, Serialize)]
pub(super) struct ArmorLoss {
    acid: Stack,
    rend: Stack,
}

impl ArmorLoss {
    pub(super) fn delta(&self) -> f32 {
        self.acid.delta() + self.rend.delta()
    }

    pub(super) fn stamp(&self, push: &mut impl FnMut(u64)) {
        for item in [self.acid, self.rend] {
            push((item.first as u64) << 32 | u64::from(item.count));
        }
    }
}

pub(super) fn shred_stamp(value: Option<Shred>) -> u64 {
    match value {
        None => 0,
        Some(Shred::Acid(v)) => (v as u64) << 32 | 1,
        Some(Shred::Rend(v)) => (v as u64) << 32 | 2,
    }
}

impl World {
    pub(super) fn apply_shred(&mut self, index: usize, source: usize, shred: Shred) {
        let loss = &mut self.units[index].armor_loss;
        let (flag, stack, value) = match shred {
            Shred::Acid(v) => (Flag::Acid, &mut loss.acid, v),
            Shred::Rend(v) => (Flag::Rend, &mut loss.rend, v),
        };
        stack.apply(value);
        self.triggered.add(flag);
        record!(self.journal, "kind":"armor_loss","unit":format!("a:{index}"),
            "source":format!("e:{source}"),"shred":shred,"per_stack":stack.first,"stacks":stack.count);
    }

    pub(super) fn frost_auras(&mut self, s: &Stage) {
        if !self.has_frost {
            return;
        }
        for (j, u) in self.units.iter_mut().enumerate() {
            if u.hp <= 0 {
                continue;
            }
            let p = s.board.center(u.pick.cell);
            let mut ratio = 0f32;
            for e in &self.active {
                let Some(aura) = s.enemies[e.spawn.enemy].abilities.frost else {
                    continue;
                };
                if e.hp > 0
                    && e.cell(s) != HIDDEN
                    && p.distance2(e.position) <= (aura.radius + 0.25).powi(2)
                {
                    ratio = ratio.min(aura.speed_ratio);
                }
            }
            if u.frost_speed_ratio != ratio {
                u.frost_speed_ratio = ratio;
                self.triggered.add(Flag::FrostAura);
                record!(self.journal,"kind":"frost_aura","unit":format!("a:{j}"),"ratio":ratio);
            }
        }
    }
}
