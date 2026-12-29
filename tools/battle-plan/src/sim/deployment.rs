use super::*;

impl World {
    pub(super) fn occupied(&self, cell: u16) -> bool {
        self.units.iter().any(|u| u.hp > 0 && u.pick.cell == cell)
    }

    fn free(&self, s: &Stage) -> bool {
        self.units.len() < s.rules.squad.min(ACTION_CAP)
            && self.units.len() - self.deaths < s.rules.limit
    }

    pub(super) fn grant(&mut self, s: &Stage, n: i32) {
        self.dp = self.dp.saturating_add(n).min(s.rules.cap);
    }

    pub(super) fn affordable(&self, s: &Stage, p: Pick) -> u32 {
        if !self.free(s) || self.occupied(p.cell) {
            return NEVER;
        }
        let gap = s.ops[p.op].cost - self.dp;
        if gap <= 0 {
            return self.tick.saturating_add(1);
        }
        (self.tick / s.rules.interval)
            .saturating_add(gap as u32)
            .saturating_mul(s.rules.interval)
    }

    pub(super) fn deploy(&mut self, s: &Stage, p: Pick) -> Result<()> {
        let op = &s.ops[p.op];
        ensure!(self.free(s), "deployment_limit");
        ensure!(!self.disabled[p.op], "operator_reused_or_disabled");
        ensure!(
            !self.blocked.has(p.cell)
                && !self.occupied(p.cell)
                && op.tile & s.board.tiles[p.cell as usize].deploy != 0,
            "illegal_tile"
        );
        ensure!(op.cost <= self.dp, "insufficient_dp");
        if let Some(log) = self.review.as_mut() {
            log.occupied.insert(self.tick,self.units.iter().filter(|op|op.hp>0)
                .map(|u|s.board.rc(u.pick.cell)).collect());
        }
        self.dp -= op.cost;
        self.disabled[p.op] = true;
        self.units.push(Unit {
            pick: p,
            mask: s.board.mask(p.cell, p.dir, &op.range),
            hp: op.hp,
            used: 0,
            ready: self.tick.saturating_add(1),
            income: op
                .income
                .as_ref()
                .map_or(NEVER, |i| self.tick.saturating_add(i.first.max(1))),
            deployed: self.tick,
            until: 0,
            drone_target: None,
            drone_stacks: 0,
            skill_ready: match op.skill {
                Some(Skill::Window { first, .. }) => self.tick + first.max(1),
                _ => NEVER,
            },
            sp: match op.skill {
                Some(Skill::Strike { initial, .. }) => initial,
                _ => 0,
            },
        });
        Ok(())
    }
}
