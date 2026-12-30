use super::*;
use crate::stage::enemy::Dyegrd;

#[derive(Clone, Copy, Serialize)]
struct Strike {
    target: usize,
    impact: u32,
    aoe: bool,
}

#[derive(Clone, Serialize)]
pub(super) struct State {
    skill_ready: u32,
    busy_until: u32,
    immobile_since: Option<u32>,
    strike: Option<Strike>,
}

impl State {
    pub(super) fn new(rule: Dyegrd, tick: u32) -> Self {
        Self {
            skill_ready: tick.saturating_add(rule.skill_initial),
            busy_until: 0,
            immobile_since: None,
            strike: None,
        }
    }

    pub(super) fn stamp(&self, push: &mut impl FnMut(u64)) {
        push((u64::from(self.skill_ready) << 32) | u64::from(self.busy_until));
        push(u64::from(self.immobile_since.unwrap_or(NEVER)));
        push(self.strike.is_some() as u64);
        if let Some(hit) = self.strike {
            push(hit.target as u64);
            push(u64::from(hit.impact) << 1 | u64::from(hit.aoe));
        }
    }
}

impl Target {
    pub(in crate::sim) fn dyegrd_busy(&self, tick: u32) -> bool {
        self.engagement
            .as_ref()
            .and_then(|link| link.dyegrd.as_ref())
            .is_some_and(|state| state.immobile_since.is_some() || tick < state.busy_until)
    }
}

impl World {
    fn dyegrd_target(&self, s: &Stage, i: usize, radius: f32) -> Option<usize> {
        let origin = self.active[i].position;
        self.active
            .iter()
            .filter(|e| {
                e.hp > 0
                    && s.enemies[e.spawn.enemy].miner()
                    && e.cell(s) != HIDDEN
                    && e.overlaps(s, origin, radius)
            })
            .max_by_key(|e| {
                (
                    s.enemies[e.spawn.enemy].taunt,
                    e.base.saturating_add(e.spawn.tick),
                    e.spawn.ordinal,
                )
            })
            .map(|e| e.spawn.ordinal)
    }

    fn dyegrd_impact(&mut self, s: &Stage, i: usize, rule: Dyegrd, hit: Strike) -> Result<()> {
        let source = &self.active[i];
        let actor = source.spawn.ordinal;
        let Some(target) = self
            .active
            .iter()
            .find(|e| e.spawn.ordinal == hit.target && e.hp > 0 && e.cell(s) != HIDDEN)
        else {
            record!(self.journal,"kind":"dyegrd_miss","unit":format!("e:{actor}"),"target":format!("e:{}",hit.target));
            return Ok(());
        };
        let center = target.position;
        let power = source.power(s, if hit.aoe { rule.skill_scale } else { 1. });
        let origin = source.ground_cell(s);
        self.triggered.add(Flag::DyegrdStrike);
        // 施法选择器要求矿工标记，落点处 AOEDamage 重新筛全体敌对地面目标。
        for e in &mut self.active {
            if e.spawn.ordinal != hit.target
                && !(hit.aoe
                    && s.enemies[e.spawn.enemy].civilian()
                    && e.hp > 0
                    && e.cell(s) != HIDDEN
                    && !e.air(s)
                    && e.overlaps(s, center, rule.skill_radius))
            {
                continue;
            }
            let amount = damage(power, e.defense(s), e.stats.res, Effect::Physical);
            e.lose_hp(s, amount);
            self.triggered.add(Flag::CivilianHit);
            record!(self.journal,"kind":"dyegrd_strike","unit":format!("e:{actor}"),
                "target":format!("e:{}",e.spawn.ordinal),"aoe":hit.aoe,"amount":amount,"hp":e.hp);
        }
        if hit.aoe {
            let hits = |cell: u16| {
                cell != HIDDEN
                    && !s.board.tiles[cell as usize].no_ground_block
                    && center.distance2(s.board.center(cell)) <= (rule.skill_radius + 0.25).powi(2)
            };
            self.hit_summons(s, actor, origin, power, Effect::Physical, 0, hits);
            for j in 0..self.units.len() {
                let u = &self.units[j];
                if u.hp > 0 && hits(u.pick.cell) && u.exposed_to(s, &self.active[i]) {
                    self.hurt(s, i, j, Effect::Physical, rule.skill_scale)?;
                }
            }
        }
        Ok(())
    }

    pub(in crate::sim) fn dyegrd_tick(&mut self, s: &Stage, i: usize) -> Result<()> {
        let t = self.tick;
        let e = &mut self.active[i];
        let Some(rule) = s.enemies[e.spawn.enemy].abilities.dyegrd else {
            return Ok(());
        };
        if e.hp <= 0 || e.pending_born.is_some() {
            return Ok(());
        }
        let actor = e.spawn.ordinal;
        let link = e.engagement.as_mut().unwrap();
        let state = link.dyegrd.as_mut().unwrap();
        // delay_dot 失效时才创建不可移动的 delay_dot_core，后者等待首个完整周期。
        // 计时独立于索敌，即使从未进入战斗也会触发。
        if let Some(start) = state.immobile_since {
            if health::periodic(t.saturating_sub(start), rule.decay_period_seconds) {
                let amount = Hp::from(e.stats.max_hp).scaled(rule.decay_ratio);
                e.lose_hp(s, amount);
                self.triggered.add(Flag::DyegrdDecay);
                record!(self.journal,"kind":"dyegrd_decay","unit":format!("e:{actor}"),"amount":amount,"hp":e.hp);
                if e.hp <= 0 {
                    return Ok(());
                }
            }
        } else if health::periodic_from(
            t.saturating_sub(link.since),
            rule.decay_delay_seconds,
            rule.decay_period_seconds,
        ) {
            state.immobile_since = Some(t);
            record!(self.journal,"kind":"dyegrd_immobile","unit":format!("e:{actor}"));
        }
        let state = e.engagement.as_mut().unwrap().dyegrd.as_mut().unwrap();
        if state.strike.is_some_and(|hit| t >= hit.impact) {
            let hit = state.strike.take().unwrap();
            return self.dyegrd_impact(s, i, rule, hit);
        }
        if t < state.busy_until || t < e.stunned_until || t < state.skill_ready.min(e.ready) {
            return Ok(());
        }
        let skill_ready = t >= state.skill_ready;
        let attack_ready = t >= e.ready;
        if e.cell(s) == HIDDEN {
            return Ok(());
        }
        let skill = skill_ready
            .then(|| self.dyegrd_target(s, i, rule.skill_radius))
            .flatten();
        let (target, aoe, windup, duration) = if let Some(target) = skill {
            (target, true, rule.skill_windup, rule.skill_cast)
        } else if attack_ready && let Some(target) = self.dyegrd_target(s, i, rule.attack_radius) {
            (target, false, rule.attack_windup, rule.attack_cast)
        } else {
            return Ok(());
        };
        self.triggered.add(Flag::CivilianAim);
        let e = &mut self.active[i];
        let state = e.engagement.as_mut().unwrap().dyegrd.as_mut().unwrap();
        if aoe {
            state.skill_ready = t.saturating_add(rule.skill_cooldown);
        } else {
            e.ready = t.saturating_add(e.stats.interval);
        }
        let impact = t.saturating_add(windup);
        state.busy_until = t.saturating_add(duration);
        state.strike = Some(Strike {
            target,
            impact,
            aoe,
        });
        record!(self.journal,"kind":"dyegrd_cast","unit":format!("e:{actor}"),
            "target":format!("e:{target}"),"aoe":aoe,"impact":impact,"until":state.busy_until);
        Ok(())
    }
}
