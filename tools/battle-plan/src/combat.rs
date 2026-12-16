//! Combat effects kept separate from scheduling and replay bookkeeping.
use super::*;
use std::cmp::Reverse;

impl World {
    pub(super) fn use_skill(&mut self, s: &Stage, i: usize) -> Result<()> {
        let u = &mut self.units[i];
        let op = &s.ops[u.pick.op];
        let Some(Skill::Window {
            charge, duration, ..
        }) = op.skill
        else {
            bail!("not_manual_skill")
        };
        ensure!(
            u.hp > 0 && self.tick >= u.skill_ready && u.deployed < self.tick,
            "skill_not_ready"
        );
        ensure!(
            self.activations.len() < MAX_ACTIVATIONS,
            "too_many_activations"
        );
        u.until = self.tick.saturating_add(duration);
        u.skill_ready = u.until.saturating_add(charge);
        self.activations.push(Activation {
            tick: self.tick,
            operator: op.member.id.clone(),
        });
        Ok(())
    }
    pub(super) fn activate(&mut self, s: &Stage) -> Result<()> {
        for (i, u) in self.units.iter().enumerate() {
            if u.hp <= 0 || self.tick < u.skill_ready {
                continue;
            }
            let op = &s.ops[u.pick.op];
            let should = if op.effect == Effect::Heal {
                self.units
                    .iter()
                    .any(|v| v.hp > 0 && v.hp < s.ops[v.pick.op].hp && u.mask.has(v.pick.cell))
            } else {
                u.used > 0
                    || self
                        .active
                        .iter()
                        .any(|e| u.mask.has(e.cell(s)) && (op.air || !s.tracks[e.spawn.track].air))
            };
            if should {
                return self.use_skill(s, i);
            }
        }
        Ok(())
    }
    pub(super) fn attack(&mut self, s: &Stage, b: &Budget) -> Result<()> {
        for j in 0..self.units.len() {
            let u = &self.units[j];
            if u.hp <= 0 || u.ready > self.tick {
                continue;
            }
            // The event loop polls once per event. Poll again inside long
            // enemy lists, not on each of a handful of active operators.
            let op = &s.ops[u.pick.op];
            let mask = u.mask;
            let origin = u.pick.cell;
            let mut attack = op.attack;
            let mut cooldown = op.interval;
            let mut targets = op.hits;
            let mut times = i32::from(op.traits.hits);
            let mut kill_dp = 0i32;
            let mut drone_target = u.drone_target;
            let mut drone_stacks = u.drone_stacks;
            let mut next_sp = u.sp;
            match op.skill {
                Some(Skill::Window {
                    attack: bonus,
                    speed,
                    ..
                }) if self.tick < u.until => {
                    attack = (op.attack as f32 * (1. + bonus)).round() as i32;
                    cooldown = crate::roster::period(
                        op.base_attack_time,
                        (op.attack_speed + speed).max(20.),
                    )?;
                }
                Some(Skill::Strike {
                    scale,
                    required,
                    times: n,
                    targets: q,
                    ..
                }) if u.sp >= required => {
                    attack = (op.attack as f32 * scale).round() as i32;
                    targets = targets.max(q);
                    times = i32::from(n);
                    next_sp = 0;
                }
                Some(Skill::Strike { .. }) => next_sp += 1,
                _ => {}
            }
            let mut acted = false;
            if op.effect == Effect::Heal {
                let mut chosen = 0u64;
                for _ in 0..op.hits {
                    let mut pick: Option<usize> = None;
                    for (k, v) in self.units.iter().enumerate() {
                        let top = s.ops[v.pick.op].hp;
                        if v.hp == 0
                            || v.hp == top
                            || !mask.has(v.pick.cell)
                            || chosen & (1u64 << k) != 0
                        {
                            continue;
                        }
                        if pick.is_none_or(|i| {
                            i64::from(v.hp) * i64::from(s.ops[self.units[i].pick.op].hp)
                                < i64::from(self.units[i].hp) * i64::from(top)
                        }) {
                            pick = Some(k)
                        }
                    }
                    let Some(idx) = pick else { break };
                    chosen |= 1u64 << idx;
                    let v = &mut self.units[idx];
                    let scale = if s.board.distance2(v.pick.cell, origin) > 4 {
                        op.traits.distant_heal
                    } else {
                        1.
                    };
                    v.hp =
                        v.hp.saturating_add((attack as f32 * scale).round() as i32)
                            .min(s.ops[v.pick.op].hp);
                    acted = true;
                }
            } else {
                let mut picked = [usize::MAX; 16];
                for k in 0..usize::from(targets).min(picked.len()) {
                    let mut best = None;
                    for (i, e) in self.active.iter().enumerate() {
                        if i != 0 && i & 255 == 0 && b.should_stop() {
                            bail!("interrupted")
                        }
                        if e.hp <= 0 || picked[..k].contains(&i) {
                            continue;
                        }
                        let tr = &s.tracks[e.spawn.track];
                        let n = &tr.nodes[e.node];
                        if !mask.has(n.cell) || tr.air && !op.air {
                            continue;
                        }
                        let def = &s.enemies[e.spawn.enemy];
                        let priority = match op.kind.as_str() {
                            "longrange" => i64::from(def.defense),
                            "siegesniper" => -i64::from(def.mass),
                            _ => 0,
                        };
                        let key = (
                            e.blocked != Some(j),
                            op.air_first && !tr.air,
                            priority,
                            Reverse(def.taunt),
                            n.remaining,
                            e.spawn.ordinal,
                            i,
                        );
                        if best.is_none_or(|old| key < old) {
                            best = Some(key)
                        }
                    }
                    let Some((_, _, _, _, _, _, idx)) = best else {
                        break;
                    };
                    picked[k] = idx;
                    let center = self.active[idx].cell(s);
                    let mut hit = |e: &mut Target| {
                        let d = &s.enemies[e.spawn.enemy];
                        let scale = if e.blocked == Some(j) {
                            1.
                        } else {
                            op.traits.non_blocked
                        };
                        let power = (attack as f32 * scale).round() as i32;
                        let effect = if op.kind == "artsprotector" && self.tick < u.until {
                            Effect::Arts
                        } else {
                            op.effect
                        };
                        let mut value =
                            damage(power, d.defense, d.res, effect).saturating_mul(times);
                        if op.traits.aftershock > 0. {
                            let extra = (power as f32 * op.traits.aftershock).round() as i32;
                            value = value.saturating_add(damage(extra, d.defense, d.res, effect));
                        }
                        if let Some(drone) = op.traits.drone {
                            if drone_target != Some(e.spawn.ordinal) {
                                drone_target = Some(e.spawn.ordinal);
                                drone_stacks = 0;
                            }
                            let factor = (drone.initial + f32::from(drone_stacks) * drone.step)
                                .min(drone.max);
                            let extra = (power as f32 * factor).round() as i32;
                            value = value.saturating_add(damage(extra, d.defense, d.res, effect));
                            drone_stacks = drone_stacks.saturating_add(1).min(drone.stacks);
                        }
                        if value >= e.hp {
                            kill_dp += op.traits.kill_dp
                        }
                        e.hp = (e.hp - value).max(0);
                    };
                    if op.aoe {
                        for e in &mut self.active {
                            if e.hp > 0
                                && e.cell(s) != HIDDEN
                                && s.board.distance2(e.cell(s), center) <= 1
                                && (!s.tracks[e.spawn.track].air || op.air)
                            {
                                hit(e)
                            }
                        }
                    } else {
                        hit(&mut self.active[idx])
                    }
                    acted = true;
                }
            }
            if acted {
                let current = &mut self.units[j];
                current.ready = self.tick.saturating_add(cooldown);
                current.sp = next_sp;
                current.drone_target = drone_target;
                current.drone_stacks = drone_stacks;
                self.grant(s, kill_dp);
            }
        }
        for e in &self.active {
            if e.hp != 0 {
                continue;
            }
            self.kills += 1;
            self.dp = (self.dp + s.rules.on_kill).min(s.rules.cap);
            if let Some(k) = e.blocked {
                self.units[k].used -= s.enemies[e.spawn.enemy].block
            }
        }
        self.active.retain(|e| e.hp > 0);
        Ok(())
    }
    pub(super) fn retaliation(&mut self, s: &Stage, b: &Budget) -> Result<()> {
        for i in 0..self.active.len() {
            if i != 0 && i & 127 == 0 && b.should_stop() {
                bail!("interrupted")
            }
            let e = &self.active[i];
            let def = &s.enemies[e.spawn.enemy];
            let cell = e.cell(s);
            if e.ready > self.tick || def.attack == 0 || cell == HIDDEN {
                continue;
            }
            let target = e.blocked.or_else(|| {
                if def.radius <= 0. {
                    return None;
                }
                self.units
                    .iter()
                    .enumerate()
                    .filter(|(_, u)| {
                        u.hp > 0
                            && s.board.distance2(cell, u.pick.cell) as f32
                                <= def.radius * def.radius
                    })
                    .max_by_key(|(j, u)| (s.ops[u.pick.op].taunt, *j))
                    .map(|(j, _)| j)
            });
            let Some(j) = target else { continue };
            let u = &mut self.units[j];
            let op = &s.ops[u.pick.op];
            let defense = match op.skill {
                Some(Skill::Window { defense, .. }) if self.tick < u.until => {
                    (op.defense as f32 * (1. + defense)).round() as i32
                }
                _ => op.defense,
            };
            let hit = damage(def.attack, defense, op.res, def.effect);
            u.hp = (u.hp - hit).max(0);
            if u.hp == 0 {
                self.deaths += 1;
                self.first_death.get_or_insert(Incident {
                    tick: self.tick,
                    index: j,
                    hp: 0,
                });
                for e in &mut self.active {
                    if e.blocked == Some(j) {
                        e.blocked = None
                    }
                }
            }
            self.active[i].ready = self.tick.saturating_add(def.interval);
        }
        Ok(())
    }
}
