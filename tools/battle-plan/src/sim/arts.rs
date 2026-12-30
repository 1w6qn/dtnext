use super::*;
use crate::roster::Operator;
use frames::Flag;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Debuff {
    pub until: u32,
    pub res: i32,
    pub addition: i32,
}

impl Target {
    pub(super) fn arts_damage(&self, s: &Stage, power: impl Into<Hp>) -> Hp {
        let power = power.into();
        let def = &self.stats;
        let res = def.res.saturating_add(self.medic_res(s));
        let Some(d) = self.arts_debuff else {
            return damage(power, def.defense, res, Effect::Arts);
        };
        damage(
            power.plus(d.addition),
            def.defense,
            res + d.res,
            Effect::Arts,
        )
    }

    pub(super) fn debuff(
        &mut self,
        op: &Operator,
        index: usize,
        t: u32,
        events: &mut Option<Vec<serde_json::Value>>,
    ) {
        if let Some(d) = op.traits.arts_debuff {
            self.arts_debuff = Some(Debuff {
                until: t.saturating_add(d.duration),
                res: d.res,
                addition: d.addition,
            });
            record!(*events,"kind":"arts_debuff","unit":format!("a:{index}"),"target":format!("e:{}",self.spawn.ordinal),"effect":self.arts_debuff);
        }
    }
}

impl World {
    fn random_enemy(
        &mut self,
        s: &Stage,
        source: usize,
        kind: &str,
        exclude: Option<usize>,
    ) -> Result<Option<usize>> {
        let unit = &self.units[source];
        let op = &s.ops[unit.pick.op];
        let choices = self
            .active
            .iter()
            .enumerate()
            .filter(|(i, e)| {
                Some(*i) != exclude
                    && e.targetable(s, self.tick)
                    && (op.air || !e.air(s))
                    && e.in_range(s, &unit.mask)
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if choices.is_empty() {
            return Ok(None);
        }
        let chosen = self
            .rng
            .choose_enemy(kind, source, &choices, &self.active)?;
        Ok(Some(choices[chosen]))
    }

    pub(super) fn mass_arts(&mut self, s: &Stage, source: usize, primary: usize) -> Result<()> {
        let u = &self.units[source];
        let op = &s.ops[u.pick.op];
        let Some(rule) = op.traits.mass_arts else {
            return Ok(());
        };
        let Some((idx, e)) = self
            .active
            .iter_mut()
            .enumerate()
            .find(|(_, e)| e.spawn.ordinal == primary && e.hp > 0)
        else {
            return Ok(());
        };
        if !e.accepts_hit(
            s,
            self.tick,
            source,
            Effect::Arts,
            &mut self.rng,
            &mut self.triggered,
            &mut self.journal,
        )? {
            return Ok(());
        }
        let mass = s.enemies[e.spawn.enemy].mass;
        let scale = if mass <= rule.threshold {
            rule.light
        } else {
            rule.heavy
        };
        let bonus = match op.skill {
            Some(Skill::Window { attack, .. }) if self.tick < u.until => attack,
            Some(Skill::Toggle { attack, .. }) if u.toggle => attack,
            _ => 0.,
        };
        let panel = u.attack_panel(
            op,
            u.training(op, self.tick).0,
            u.battle_bonus(op).attack,
            bonus,
            self.tick,
        );
        let amount = e.arts_damage(s, (panel * scale).round() as i32);
        let amount = e.incoming(s, u.pick.cell, &self.units, self.tick, Effect::Arts, amount);
        e.lose_hp(s, amount);
        self.triggered.add(Flag::MassArts);
        record!(self.journal,"kind":"mass_arts","unit":format!("a:{source}"),"target":format!("e:{primary}"),"mass":mass,"scale":scale,"amount":amount,"hp":e.hp);
        self.apply_necrosis(s, source, idx, amount, 0.)
    }

    pub(super) fn extra_arts(
        &mut self,
        s: &Stage,
        source: usize,
        primary: usize,
        power: i32,
    ) -> Result<()> {
        let op = &s.ops[self.units[source].pick.op];
        let Some(extra) = op.traits.extra_arts else {
            return Ok(());
        };
        self.triggered.add(Flag::ExtraArts);
        if !self
            .rng
            .check("extra_arts_proc", source, primary, extra.prob)?
        {
            return Ok(());
        }
        let Some(idx) = self.random_enemy(s, source, "extra_arts_target", None)? else {
            return Ok(());
        };
        let e = &mut self.active[idx];
        if !e.accepts_hit(
            s,
            self.tick,
            source,
            Effect::Arts,
            &mut self.rng,
            &mut self.triggered,
            &mut self.journal,
        )? {
            return Ok(());
        }
        e.debuff(op, source, self.tick, &mut self.journal);
        if op.traits.arts_debuff.is_some() {
            self.triggered.add(Flag::ArtsDebuff);
        }
        let amount = e.arts_damage(s, (power as f32 * extra.scale).round() as i32);
        let amount = e.incoming(
            s,
            self.units[source].pick.cell,
            &self.units,
            self.tick,
            Effect::Arts,
            amount,
        );
        e.lose_hp(s, amount);
        if e.hp > 0 {
            self.triggered.add(Flag::Sluggish);
            e.slow_until = e.slow_until.max(self.tick.saturating_add(extra.sluggish));
        }
        record!(self.journal,"kind":"extra_arts","unit":format!("a:{source}"),"target":format!("e:{}",e.spawn.ordinal),"amount":amount,"hp":e.hp,"slow_until":e.slow_until);
        self.apply_necrosis(s, source, idx, amount, power as f32 * extra.element_scale)?;
        Ok(())
    }

    pub(super) fn execute_aura(&mut self, s: &Stage, j: usize) -> Result<()> {
        let u = &self.units[j];
        if u.hp == 0 || u.until <= self.tick {
            return Ok(());
        }
        let op = &s.ops[u.pick.op];
        let Some(Skill::Window {
            execute_scale: Some(scale),
            execute_damage,
            attack,
            ..
        }) = op.skill
        else {
            return Ok(());
        };
        let bonus = attack
            + u.attack_bonus
            + u.infection.map_or(0., |a| a.attack)
            + u.training(op, self.tick).0;
        let power = (op.attack as f32 * (1. + op.talents.attack_ratio(bonus))).round() as i32;
        let mask = u.mask;
        for i in 0..self.active.len() {
            let e = &mut self.active[i];
            if !e.in_range(s, &mask) {
                if e.executed_by == Some(j) {
                    e.executed_by = None;
                }
                continue;
            }
            if !e.targetable(s, self.tick)
                || e.executed_by == Some(j)
                || e.hp.as_f32() >= scale * power as f32
            {
                continue;
            }
            self.triggered.add(Flag::Execute);
            e.executed_by = Some(j);
            let hp = e.hp;
            let amount = e.single_damage(s, execute_damage.into());
            e.lose_hp(s, amount);
            record!(self.journal,"kind":"execute","unit":format!("a:{j}"),"target":format!("e:{}",e.spawn.ordinal),"previous_hp":hp,"amount":amount,"hp":e.hp);
            if e.hp > 0 {
                continue;
            }
            let Some(next) = self.random_enemy(s, j, "execute_transfer", Some(i))? else {
                continue;
            };
            self.triggered.add(Flag::Transfer);
            let target = &mut self.active[next];
            let ordinal = target.spawn.ordinal;
            if !target.accepts_hit(
                s,
                self.tick,
                j,
                Effect::Arts,
                &mut self.rng,
                &mut self.triggered,
                &mut self.journal,
            )? {
                continue;
            }
            target.debuff(op, j, self.tick, &mut self.journal);
            if op.traits.arts_debuff.is_some() {
                self.triggered.add(Flag::ArtsDebuff);
            }
            let amount = target.incoming(
                s,
                self.units[j].pick.cell,
                &self.units,
                self.tick,
                Effect::Arts,
                target.arts_damage(s, hp),
            );
            target.lose_hp(s, amount);
            record!(self.journal,"kind":"execute_transfer","unit":format!("a:{j}"),"target":format!("e:{ordinal}"),"amount":amount,"hp":target.hp);
            self.apply_necrosis(s, j, next, amount, 0.)?;
            self.extra_arts(s, j, ordinal, power)?;
        }
        Ok(())
    }
}
