use super::*;
use frames::Flag;

impl World {
    pub(super) fn flying_guard(&self, s: &Stage, i: usize) -> (u8, f32) {
        let u = &self.units[i];
        if !u.blocks_air(s) {
            return (0, 1.);
        }
        self.units
            .iter()
            .filter(|source| source.hp > 0 && source.mask.has(u.pick.cell))
            .filter_map(|source| s.ops[source.pick.op].traits.flying_guard)
            .fold((0, 1f32), |(block, factor), v| {
                (block.max(v.block), factor.min(v.damage_taken))
            })
    }

    pub(super) fn refresh_flying_guard(&mut self, s: &Stage) {
        for i in 0..self.units.len() {
            if self.units[i].hp > 0 && self.units[i].blocks_air(s) {
                self.recalculate_block(s, i)
            }
        }
    }

    pub(super) fn refresh_bonuses(&mut self, s: &Stage, target: usize) {
        if self.units[target].hp <= 0 {
            return;
        }
        let mut attack = 0.;
        let mut hp = self.health_aura(s, target);
        for source in &self.units {
            if source.hp > 0
                && source.buff_targets.contains(&target)
                && let Some((_, a, h)) = s.ops[source.pick.op].traits.deploy_buff
            {
                attack += a;
                hp += h;
            }
        }
        let u = &mut self.units[target];
        let op = &s.ops[u.pick.op];
        if let Some(Skill::Window { hp: bonus, .. }) = op.skill
            && self.tick < u.until
        {
            hp += bonus;
        }
        let doll = u.substitute(op);
        hp += doll.map_or(0., |d| d.hp);
        let idle = self.tick >= u.until && !u.toggle && u.doll.is_none();
        if idle {
            hp += op.traits.deploy.idle_hp;
        }
        let new_max = ((op.hp as f32 * (1. + op.talents.hp_ratio(hp))).round() as i32)
            .saturating_add(u.song.hp)
            .max(1);
        // 最大生命值变化保留当前生命比例。
        u.hp = u.hp.rescale(u.max_hp, new_max);
        u.max_hp = new_max;
        u.attack_bonus = attack + s.board.tiles[usize::from(u.pick.cell)].wind_attack(u.pick.dir);
        let regen = match op.skill {
            Some(Skill::Toggle { regen_ratio, .. }) if u.toggle => regen_ratio,
            Some(Skill::Window { regen_ratio, .. }) if self.tick < u.until => regen_ratio,
            _ => 0.,
        };
        u.regeneration.set_rate(
            effects::recovery_rate(
                new_max,
                op.traits.regen_ratio
                    + doll.map_or(0., |d| d.regen_ratio)
                    + regen
                    + (if idle {
                        op.traits.deploy.idle_regen
                    } else {
                        0.
                    })
                    + s.board.tiles[u.pick.cell as usize].terrain.heal_ratio,
            )
            .saturating_add(u.song.recovery),
        );
    }

    pub(super) fn remove_aura(&mut self, s: &Stage, index: usize) {
        let targets = std::mem::take(&mut self.units[index].buff_targets);
        for target in targets {
            if self.units[target].hp == 0 {
                continue;
            }
            self.refresh_bonuses(s, target);
            record!(self.journal,"kind":"buff_end","unit":format!("a:{index}"),"target":format!("a:{target}"));
        }
    }

    pub(super) fn deploy_auras(&mut self, s: &Stage) -> Result<()> {
        let new = self.units.len() - 1;
        for index in 0..=new {
            let source = &self.units[index];
            let Some((capacity, _, _)) = s.ops[source.pick.op].traits.deploy_buff else {
                continue;
            };
            if source.hp == 0 || source.buff_targets.len() >= capacity as usize {
                continue;
            }
            let mut candidates = if index == new {
                (0..new)
                    .filter(|&i| self.units[i].hp > 0)
                    .collect::<Vec<_>>()
            } else {
                vec![new]
            };
            while !candidates.is_empty() && self.units[index].buff_targets.len() < capacity as usize
            {
                let slots = capacity as usize - self.units[index].buff_targets.len();
                let choose = if candidates.len() > slots {
                    self.triggered.add(Flag::AuraRoll);
                    self.rng.choose_ally(index, &candidates)?
                } else {
                    0
                };
                let target = candidates.remove(choose);
                self.units[index].buff_targets.push(target);
                self.refresh_bonuses(s, target);
                self.triggered.add(Flag::Aura);
                let u = &self.units[target];
                record!(self.journal,"kind":"buff","unit":format!("a:{index}"),"target":format!("a:{target}"),"max_hp":u.max_hp,"hp":u.hp,"attack_bonus":u.attack_bonus);
            }
        }
        Ok(())
    }
}
