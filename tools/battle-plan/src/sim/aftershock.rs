use super::*;
use crate::roster::Afterimage;
use frames::Flag;

impl World {
    pub(super) fn aftershocks(
        &mut self,
        s: &Stage,
        owner: usize,
        panel: i32,
        prob: f32,
        hits: &[(usize, Hp)],
    ) -> Result<()> {
        let op = &s.ops[self.units[owner].pick.op];
        if op.traits.afterimage.is_some() {
            self.triggered.add(Flag::Afterimage);
        }
        for _ in 0..op.traits.aftershocks {
            let mut explosions = Vec::new();
            for &(i, amount) in hits {
                let e = &mut self.active[i];
                if e.hp <= 0 {
                    continue;
                }
                if !e.accepts_hit(
                    s,
                    self.tick,
                    owner,
                    Effect::Physical,
                    &mut self.rng,
                    &mut self.triggered,
                    &mut self.journal,
                )? {
                    continue;
                }
                let amount = e.incoming(
                    s,
                    self.units[owner].pick.cell,
                    &self.units,
                    self.tick,
                    Effect::Physical,
                    amount,
                );
                e.lose_hp(s, amount);
                record!(self.journal,"kind":"aftershock","unit":format!("a:{owner}"),"target":format!("e:{}",e.spawn.ordinal),"amount":amount,"hp":e.hp);
                // 未附着目标同样参与独立概率判定，影响后续抽取位置。
                if let Some(rule) = op.traits.afterimage
                    && self
                        .rng
                        .check("afterimage_roll", owner, e.spawn.ordinal, prob)?
                    && e.marked_by == Some(owner)
                {
                    e.marked_by = None;
                    explosions.push((e.position, e.spawn.ordinal, rule));
                }
            }
            for (point, source, mark) in explosions {
                self.detonate(s, owner, source, point, panel, mark)?;
            }
        }
        Ok(())
    }

    fn detonate(
        &mut self,
        s: &Stage,
        owner: usize,
        source: usize,
        point: Point,
        panel: i32,
        mark: Afterimage,
    ) -> Result<()> {
        self.triggered.add(Flag::Detonation);
        let power = (panel as f32 * mark.scale).round() as i32;
        record!(self.journal,"kind":"detonation","unit":format!("a:{owner}"),"target":format!("e:{source}"),"radius":mark.radius);
        for e in &mut self.active {
            if e.hp <= 0
                || s.enemies[e.spawn.enemy].untargetable
                || e.cell(s) == HIDDEN
                || point.distance2(e.position) > mark.radius * mark.radius
            {
                continue;
            }
            if !e.accepts_hit(
                s,
                self.tick,
                owner,
                Effect::Physical,
                &mut self.rng,
                &mut self.triggered,
                &mut self.journal,
            )? {
                continue;
            }
            let amount = e.incoming(
                s,
                self.units[owner].pick.cell,
                &self.units,
                self.tick,
                Effect::Physical,
                damage(power, e.defense(s), e.stats.res, Effect::Physical),
            );
            e.lose_hp(s, amount);
            record!(self.journal,"kind":"hit","unit":format!("a:{owner}"),"target":format!("e:{}",e.spawn.ordinal),"effect":Effect::Physical,"amount":amount,"hp":e.hp,"hits":1,"strike":false);
            e.stun(
                s,
                self.tick,
                mark.stun,
                &mut self.triggered,
                &mut self.journal,
            );
        }
        Ok(())
    }
}
