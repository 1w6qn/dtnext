use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(in crate::sim) enum Mark {
    Unit(usize),
    Barrier(u16),
}

impl From<usize> for Mark {
    fn from(index: usize) -> Self {
        Self::Unit(index)
    }
}

impl Mark {
    pub(in crate::sim) fn stamp(self) -> u64 {
        match self {
            Self::Unit(n) => n as u64,
            Self::Barrier(cell) => (1 << 63) | u64::from(cell),
        }
    }
    pub(in crate::sim) fn name(self, heal: bool) -> String {
        match self {
            Self::Unit(n) if heal => format!("a:{n}"),
            Self::Unit(n) => format!("e:{n}"),
            Self::Barrier(cell) => format!("b:{cell}"),
        }
    }
}

impl Attack {
    pub(super) fn strike_barrier(
        &mut self,
        s: &Stage,
        w: &mut World,
        cell: u16,
        scale: f32,
        primary: bool,
    ) {
        let Some(hp) = w.barriers.get_mut(&cell).filter(|hp| **hp > 0) else {
            return;
        };
        let stats = &s.rules.roadblocks[&cell];
        let op = &s.ops[self.op];
        let power = self.scaled_power(op, cell, false, false, false, scale, primary);
        let defense = stats.defense.saturating_sub(op.traits.defense_penetration);
        let floor = Hp::from(power).scaled(op.traits.deploy.minimum_damage);
        let mut amount = damage(power, defense, stats.res, self.effect)
            .max(floor)
            .times(self.times);
        if op.traits.aftershock > 0. {
            let extra = (power as f32 * op.traits.aftershock).round() as i32;
            amount = amount.plus(damage(extra, defense, stats.res, self.effect));
            w.triggered.add(Flag::Aftershock);
        }
        self.hit_count = self.hit_count.saturating_add(self.times);
        *hp = hp.loss(amount);
        if op.traits.specialty.arts_heal_ratio > 0. {
            self.arts_heals
                .push(amount.scaled(op.traits.specialty.arts_heal_ratio));
        }
        w.triggered.add(Flag::BarrierHit);
        record!(w.journal,"kind":"hit","unit":format!("a:{}",self.index),"target":format!("b:{cell}"),
            "effect":self.effect,"amount":amount,"hits":self.times,"strike":self.strike_skill,"hp":*hp);
        if *hp == 0 {
            w.triggered.add(Flag::BarrierBroken);
            record!(w.journal,"kind":"roadblock_destroyed","unit":format!("b:{cell}"),"position":s.board.rc(cell));
        }
    }

    pub(super) fn splash_barriers(
        &mut self,
        s: &Stage,
        w: &mut World,
        center: Point,
        except: Option<u16>,
    ) {
        let op = &s.ops[self.op];
        for (&cell, wall) in &s.rules.roadblocks {
            if Some(cell) != except
                && w.barriers[&cell] > 0
                && s.board.center(cell).distance2(center) <= (self.radius + wall.hit_radius).powi(2)
            {
                self.splash = true;
                self.strike_barrier(s, w, cell, op.traits.splash_scale.unwrap_or(1.), false);
            }
        }
    }
}
