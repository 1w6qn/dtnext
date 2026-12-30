use super::*;

pub(super) struct Focus {
    pub(super) mask: Mask,
    pub(super) spawn: Spawn,
}

impl Focus {
    pub(super) fn new(s: &Stage, outcome: &Outcome) -> Option<Self> {
        let leak = outcome.first_leak?;
        let spawn = *s
            .waves
            .iter()
            .flat_map(|w| w.spawns.iter())
            .find(|a| a.ordinal == leak.index)?;
        if s.enemies[spawn.enemy].civilian() {
            return None;
        }
        let mut mask = Mask::default();
        for n in s.tracks[spawn.track].approach() {
            if n.cell != HIDDEN {
                mask.add(n.cell)
            }
        }
        Some(Self { mask, spawn })
    }
}

struct Obstacle {
    cell: u16,
    hp: f32,
    assigned: f32,
}

impl Obstacle {
    // 用常态攻击估计拆障速度，目标竞争、触发技能和实际拆除交给逐帧模拟。
    fn rate(&self, s: &Stage, op: &Operator) -> f32 {
        let wall = &s.rules.roadblocks[&self.cell];
        let defense = wall.defense.saturating_sub(op.traits.defense_penetration);
        let hit = damage(op.attack, defense, wall.res, op.effect).as_f32();
        hit * f32::from(op.traits.hits) * FPS as f32 / op.interval as f32
    }
}

pub(super) struct Draft<'a> {
    pub(super) prep: &'a Prepared,
    pub(super) blocked: Mask,
    pub(super) used: Vec<bool>,
    pub(super) picks: Vec<Pick>,
    pub(super) lanes: Mask,
    medics: Mask,
    frontline: Mask,
    pub(super) occupied: Mask,
    heals: usize,
    pub(super) ground: usize,
    pub(super) income: usize,
    pub(super) air: usize,
    arts: usize,
    pub(super) target: usize,
    initial_dp: i32,
    cover: [f32; LANES],
    obstacles: Vec<Obstacle>,
    projected: u32,
}

impl<'a> Draft<'a> {
    pub(super) fn start(prep: &'a Prepared, world: &World) -> Self {
        let mut d = Self {
            prep,
            blocked: world.blocked,
            used: world.disabled.clone(),
            picks: Vec::new(),
            lanes: Mask::default(),
            medics: Mask::default(),
            frontline: Mask::default(),
            occupied: Mask::default(),
            heals: 0,
            ground: 0,
            income: 0,
            air: 0,
            arts: 0,
            target: prep
                .stage
                .rules
                .squad
                .min(ACTION_CAP)
                .saturating_sub(world.units.iter().filter(|u| !u.preplaced).count()),
            initial_dp: world.dp,
            cover: [0.; LANES],
            obstacles: world
                .barriers
                .iter()
                .filter_map(|(&cell, &hp)| {
                    (hp > 0 && prep.escort != Mask::default()).then_some(Obstacle {
                        cell,
                        hp: hp.as_f32(),
                        assigned: 0.,
                    })
                })
                .collect(),
            projected: world.tick,
        };
        for u in world.units.iter().filter(|u| u.hp > 0) {
            d.add(u.pick, u.mask, false)
        }
        d
    }
    pub(super) fn add(&mut self, p: Pick, mask: Mask, record: bool) {
        self.used[p.op] = true;
        self.blocked.add(p.cell);
        self.occupied.add(p.cell);
        let op = &self.prep.stage.ops[p.op];
        if op.effect.support() {
            self.heals += 1;
            for cell in mask.cells() {
                self.medics.add(cell)
            }
        } else {
            if op.tile & 1 != 0 {
                self.ground += 1;
                self.frontline.add(p.cell)
            }
            if op.income.is_some() {
                self.income += 1
            }
            if op.air {
                self.air += 1
            }
            if op.effect == Effect::Arts {
                self.arts += 1
            }
            let pose = Pose {
                cell: p.cell,
                dir: p.dir,
                mask,
            };
            for (i, l) in self.prep.lanes.iter().enumerate() {
                self.cover[i] += l.strength(op, &pose)
            }
            for wall in &mut self.obstacles {
                if mask.has(wall.cell) {
                    wall.assigned += wall.rate(&self.prep.stage, op);
                }
            }
            for cell in mask.cells() {
                self.lanes.add(cell)
            }
        }
        if record {
            let short = (op.cost - self.initial_dp).max(0);
            self.initial_dp = (self.initial_dp - op.cost).max(0);
            self.projected = self.projected.saturating_add(
                (short as u32).saturating_mul(self.prep.stage.rules.interval.min(3 * FPS)),
            );
            self.picks.push(p)
        }
    }
    pub(super) fn seed(&mut self, items: &[Pick]) {
        let s = &self.prep.stage;
        for &p in items {
            if self.picks.len() >= self.target {
                break;
            }
            if self.used[p.op] || self.blocked.has(p.cell) {
                continue;
            }
            let mask = s.board.mask(p.cell, p.dir, &s.ops[p.op].range);
            self.add(p, mask, true)
        }
    }
    pub(super) fn choose(
        &mut self,
        attempt: u32,
        focus: Option<&Focus>,
        rng: &mut Rng,
        b: &Budget,
    ) -> bool {
        let s = &self.prep.stage;
        let count = self.occupied.cells().count();
        let opener = count == 0;
        let mode = attempt % 11;
        let need_medic = (self.prep.threat > 275. || matches!(mode, 3 | 7 | 9))
            && count >= if mode == 3 { 2 } else { 3 };
        let economic = s.rules.interval > FPS * 3 || matches!(mode, 1 | 4);
        let jitter = if attempt == 0 {
            0.
        } else {
            0.1 + 0.09 * (attempt % 7) as f32
        };
        let mut best = 0.;
        let mut pick = None;
        let mut need = [0.; LANES];
        let mut total: f32 = 0.;
        for (i, l) in self.prep.lanes.iter().enumerate() {
            let count_scale = 1. + (l.count as f32).sqrt() * 0.25;
            let urgent = if l.earliest <= self.projected + 20 * FPS {
                1.8
            } else {
                0.8
            };
            let pressure = urgent * count_scale / (1. + self.cover[i].powi(2) * 3.);
            need[i] = pressure;
            total += pressure;
        }
        // The earliest two gates can be many DP ticks apart. A cheap
        // double-opening sometimes holds both even when no max-DPS pick
        // can reach the second lane before its first enemy exits.
        let racing = matches!(mode, 2 | 7 | 9) && count < 4 && s.rules.interval <= 3 * FPS;
        let priority = if matches!(mode, 1 | 3 | 5) {
            0.
        } else if matches!(mode, 4 | 6 | 10) {
            0.90
        } else {
            0.65
        };
        for (i, r) in self.prep.rows.iter().enumerate() {
            if i & 127 == 0 && b.should_stop() {
                return false;
            }
            if self.used[r.pick.op] || self.blocked.has(r.pick.cell) {
                continue;
            }
            let op = &s.ops[r.pick.op];
            let melee = op.tile & 1 != 0;
            let cost = op.cost as f32;
            if opener && op.cost > self.initial_dp && s.rules.interval >= crate::stage::MAX_TIME {
                continue;
            }
            let mut score = if op.effect.support() {
                if count < 2 || self.heals >= 2 || (!need_medic && count < 5) {
                    continue;
                }
                let allies = r.mask.overlap(self.occupied) as f32;
                let guards = r.mask.overlap(self.frontline) as f32;
                let repeat = r.mask.overlap(self.medics) as f32;
                if allies == 0. {
                    continue;
                }
                let force = if self.heals == 0 && need_medic {
                    1.5
                } else {
                    0.52
                };
                (allies + guards * 0.5) * force * (0.15 + r.value * 0.7) / (1. + repeat * 0.12)
            } else {
                let overlap = r.mask.overlap(self.lanes) as f32;
                let new_ground = if melee && !self.medics.has(r.pick.cell) && self.heals > 0 {
                    0.88
                } else {
                    1.
                };
                let mut v = if opener {
                    r.early * 0.88 + r.value * 0.12
                } else if count == 1 {
                    r.early * 0.3 + r.value * 0.7
                } else {
                    r.value
                };
                v *= new_ground / (1. + overlap * if mode == 6 { 0.33 } else { 0.085 });
                if priority > 0. && total > 0. {
                    let n = self.prep.lanes.len();
                    let benefit: f32 = need[..n]
                        .iter()
                        .zip(&r.powers[..n])
                        .map(|(&w, &p)| w * p.min(1.25))
                        .sum();
                    v = v * (1. - priority) + priority * benefit / total;
                }
                if melee {
                    if self.ground == 0 && count > 0 && self.prep.air < 0.8 {
                        v *= 1.72
                    }
                    if mode == 2 || mode == 6 {
                        v *= 1.42
                    }
                    if op.income.is_some() && self.income == 0 && count <= 1 {
                        v *= if economic { 4.5 } else { 1.1 }
                    }
                    if op.traits.kill_dp > 0 && economic && count <= 1 {
                        v *= 1.65
                    }
                    if op.block >= 3 && mode == 9 {
                        v *= 1.55
                    }
                } else if mode == 5 {
                    v *= 1.6
                }
                if op.air && self.air == 0 {
                    v *= 1. + self.prep.air * 2.2
                }
                if op.effect == Effect::Arts {
                    if self.arts == 0 && count >= 2 {
                        v *= 1.55
                    }
                    if matches!(mode, 4 | 8) {
                        v *= 1.6
                    }
                }
                if op.aoe && matches!(mode, 2 | 8) {
                    v *= 1.75
                }
                if racing {
                    let delay = (op.cost - self.initial_dp).max(0) as u32 * s.rules.interval;
                    let arrival = self.projected.saturating_add(delay).saturating_add(1);
                    let mut ready = 0f32;
                    for (idx, lane) in self.prep.lanes.iter().enumerate() {
                        if lane.earliest <= self.projected || self.cover[idx] >= 1.5 {
                            continue;
                        }
                        let margin = lane.earliest.saturating_sub(arrival) as f32;
                        let urgency = (9 * FPS) as f32 / (lane.earliest - self.projected) as f32;
                        let gain = r.powers[idx].min(1.15)
                            * urgency.min(3.)
                            * (margin / op.interval as f32).min(1.);
                        ready = ready.max(gain)
                    }
                    v = v * 0.48 + ready * 1.45;
                }
                if let Some(f) = focus {
                    let enemy = &s.enemies[f.spawn.enemy];
                    let air = s.tracks[f.spawn.track].air;
                    if !air || op.air {
                        let n = r.mask.overlap(f.mask) as f32;
                        let effective = damage(op.attack, enemy.defense, enemy.res, op.effect)
                            .as_f32()
                            / op.attack as f32;
                        v *= 1. + n.min(5.) * effective * 0.48;
                        if melee && !air && op.block >= enemy.block && f.mask.has(r.pick.cell) {
                            v *= 2.2
                        }
                    }
                }
                for wall in &self.obstacles {
                    if !r.mask.has(wall.cell) {
                        continue;
                    }
                    let rate = wall.rate(s, op);
                    let demand = wall.hp / 10.;
                    let gain = rate / (rate + demand) * demand / (demand + wall.assigned);
                    let route = if self.prep.escort.has(wall.cell) {
                        1.
                    } else {
                        0.35
                    };
                    let urgency = if matches!(mode, 1 | 5 | 9) && count < 2 {
                        0.45
                    } else if wall.assigned == 0. {
                        2.5
                    } else {
                        0.75
                    };
                    v += route * urgency * gain;
                }
                v
            };
            if count < 2 && s.rules.interval >= crate::stage::MAX_TIME && self.income == 0 {
                if op.income.is_some() {
                    score *= 4.
                }
                if op.traits.kill_dp > 0 {
                    score *= 2.
                }
            }
            let affordability = if opener {
                let short = (op.cost - self.initial_dp).max(0) as f32;
                1. + short * if mode == 10 { 0.025 } else { 0.13 }
            } else if count == 1 {
                1. + cost * 0.045
            } else {
                1. + cost * if mode == 1 { 0.07 } else { 0.012 }
            };
            score = score * (1. + jitter * (2. * rng.fraction() - 1.)) / affordability;
            if score > best {
                best = score;
                pick = Some(*r)
            }
        }
        if let Some(r) = pick {
            self.add(r.pick, r.mask, true);
            true
        } else {
            false
        }
    }
}
