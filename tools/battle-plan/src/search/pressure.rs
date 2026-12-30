use super::*;

pub(super) const LANES: usize = 24;

#[derive(Clone)]
pub(super) struct Lane {
    pub(super) mask: Mask,
    pub(super) air: bool,
    pub(super) earliest: u32,
    pub(super) count: usize,
    pub(super) hp: f32,
    speed: f32,
    pub(super) defense: f32,
    pub(super) res: f32,
    pub(super) block: u8,
}

impl Lane {
    fn include(&mut self, s: &Stage, a: &Spawn) {
        let e = &s.enemies[a.enemy];
        self.count += 1;
        self.hp += e.hp as f32;
        self.speed += e.speed;
        self.defense += e.defense as f32;
        self.res += e.res as f32;
        self.block = self.block.min(e.block.max(e.required_block));
    }
    fn average(&mut self) {
        let n = self.count as f32;
        self.hp /= n;
        self.speed /= n;
        self.defense /= n;
        self.res /= n;
    }
    pub(super) fn strength(&self, op: &Operator, pose: &Pose) -> f32 {
        if op.effect.support() || self.air && !op.air {
            return 0.;
        }
        let n = pose.mask.overlap(self.mask);
        if n == 0 {
            return 0.;
        }
        let holding =
            op.tile & 1 != 0 && !self.air && self.block <= op.block && self.mask.has(pose.cell);
        let seconds = n as f32 / self.speed.max(0.1)
            + if holding {
                3. + op.block as f32 * 1.25
            } else {
                0.
            };
        let dps = damage(op.attack, self.defense as i32, self.res as i32, op.effect).as_f32()
            * FPS as f32
            / op.interval as f32;
        let rate = f32::from(op.traits.hits)
            * (1. + op.traits.aftershock)
            * if op.aoe {
                1.38
            } else if op.hits > 1 {
                1.2
            } else {
                1.
            };
        (seconds * dps * rate / self.hp.max(1.)).min(3.)
    }
}

pub(super) struct Pressure {
    pub(super) lanes: Vec<Lane>,
    pub(super) escort: Mask,
    pub(super) ground: Vec<f32>,
    pub(super) air: Vec<f32>,
    pub(super) first: Vec<f32>,
    armor: Vec<f32>,
    pub(super) air_ratio: f32,
    pub(super) damage: f32,
}

fn requires_seed(op: &Operator) -> bool {
    let stochastic = |p: f32| p > 0. && p < 1.;
    let t = &op.traits;
    let (physical, arts) = match op.skill {
        Some(crate::roster::Skill::Toggle { physical_dodge, .. }) => (physical_dodge, 0.),
        Some(crate::roster::Skill::Window {
            physical_dodge,
            arts_dodge,
            ..
        }) => (physical_dodge, arts_dodge),
        _ => (0., 0.),
    };
    stochastic(t.physical_dodge)
        || stochastic(t.arts_dodge)
        || stochastic(physical)
        || stochastic(arts)
        || t.strike_proc.is_some_and(|p| stochastic(p.prob))
        || t.afterimage.is_some_and(|a| stochastic(a.prob))
        || t.extra_arts.is_some()
        || t.shadow.as_ref().is_some_and(|s| s.sp_max - s.sp_min > 1)
        || matches!(
            op.skill,
            Some(crate::roster::Skill::Window {
                execute_scale: Some(_),
                ..
            })
        )
}

impl Pressure {
    pub(super) fn build(s: &Stage, b: &Budget) -> Result<Self> {
        let mut p = Self {
            lanes: Vec::new(),
            escort: Mask::default(),
            ground: vec![0.; s.board.tiles.len()],
            air: vec![0.; s.board.tiles.len()],
            first: vec![0.; s.board.tiles.len()],
            armor: vec![0.; s.enemies.len()],
            air_ratio: 0.,
            damage: 0.,
        };
        let mut weight = 0.;
        let mut urgency = Vec::new();
        let mut base = 0u32;
        for w in &s.waves {
            for a in &w.spawns {
                if b.should_stop() {
                    bail!("interrupted")
                }
                let t = &s.tracks[a.track];
                let e = &s.enemies[a.enemy];
                if e.civilian() {
                    for n in &t.nodes {
                        if n.cell != HIDDEN {
                            p.escort.add(n.cell);
                        }
                    }
                    continue;
                }
                let value = (e.hp as f32).sqrt().min(350.);
                p.armor[a.enemy] += value;
                weight += value;
                if t.air {
                    p.air_ratio += value
                }
                p.damage += e.attack as f32 * value;
                let first = base.saturating_add(a.tick).saturating_add(t.duration(e));
                urgency.push((first, a.ordinal, *a));
            }
            base = base.saturating_add(w.earliest).saturating_add(w.post);
        }
        if weight > 0. {
            p.air_ratio /= weight;
            p.damage /= weight;
            for w in &mut p.armor {
                *w /= weight
            }
        }
        let mut distance = vec![i32::MAX; s.board.tiles.len()];
        for cell in p.escort.cells() {
            for (i, d) in distance.iter_mut().enumerate() {
                *d = (*d).min(s.board.distance2(i as u16, cell));
            }
        }
        urgency.sort_unstable_by_key(|r| (r.0, r.1));
        for (i, (first, _, a)) in urgency.into_iter().enumerate() {
            if b.should_stop() {
                bail!("interrupted")
            }
            let t = &s.tracks[a.track];
            let e = &s.enemies[a.enemy];
            let guard = match e.neutral {
                Some(crate::stage::enemy::NeutralRule::Guard {
                    only_neutral,
                    range,
                    ..
                }) if range > 0. => Some(((range + 0.1).powi(2), only_neutral)),
                _ => None,
            };
            let value = (e.hp as f32).sqrt().min(350.);
            let table = if t.air { &mut p.air } else { &mut p.ground };
            let mut seen = Mask::default();
            for n in t.approach() {
                if n.cell == HIDDEN || seen.has(n.cell) {
                    continue;
                }
                seen.add(n.cell);
                // 只提高能向护送路线开火的敌方路段权重，平民本身不是攻击目标。
                let intercept = match guard {
                    Some((radius2, only)) if distance[n.cell as usize] as f32 <= radius2 => {
                        if only { 3. } else { 2. }
                    }
                    _ => 1.,
                };
                let w = value * (0.55 + 0.45 / (1. + n.remaining as f32 / 4500.)) * intercept;
                table[n.cell as usize] += w;
                p.first[n.cell as usize] += w / (1. + (i as f32).powi(2) * 0.25);
            }
            if let Some(l) = p
                .lanes
                .iter_mut()
                .find(|l| l.air == t.air && l.mask == seen)
            {
                l.include(s, &a)
            } else if p.lanes.len() < LANES {
                let mut l = Lane {
                    mask: seen,
                    air: t.air,
                    earliest: first,
                    count: 0,
                    hp: 0.,
                    speed: 0.,
                    defense: 0.,
                    res: 0.,
                    block: u8::MAX,
                };
                l.include(s, &a);
                p.lanes.push(l)
            }
        }
        for l in &mut p.lanes {
            l.average()
        }
        Ok(p)
    }
    pub(super) fn dps(&self, s: &Stage, op: &Operator) -> f32 {
        let dps = if op.effect.support() {
            op.attack as f32
        } else {
            self.armor
                .iter()
                .zip(&s.enemies)
                .map(|(w, e)| w * damage(op.attack, e.defense, e.res, op.effect).as_f32())
                .sum()
        };
        let extra = op.traits.drone.map_or(0., |d| d.initial + d.step * 1.5) + op.traits.aftershock;
        let hits = (f32::from(op.traits.hits) + extra)
            * if op.aoe {
                1.64
            } else {
                1. + 0.33 * f32::from(op.hits.saturating_sub(1))
            };
        (dps * FPS as f32 / op.interval as f32
            * hits
            * op.skill.as_ref().map_or(1., |v| v.dps_factor()))
        .max(1.)
    }
    pub(super) fn rank(&self, s: &Stage, b: &Budget) -> Result<Vec<(usize, f32)>> {
        let mut out = Vec::new();
        for (i, op) in s.ops.iter().enumerate() {
            if b.should_stop() {
                bail!("interrupted")
            }
            if op.gaps.is_empty() && (s.identity.battle_seed.is_some() || !requires_seed(op)) {
                out.push((i, self.dps(s, op)));
            }
        }
        if out.is_empty() {
            let reasons = s
                .ops
                .iter()
                .flat_map(|op| {
                    op.gaps
                        .iter()
                        .map(|gap| format!("{}:{gap}", op.member.id))
                        .chain(
                            (s.identity.battle_seed.is_none() && requires_seed(op))
                                .then(|| format!("{}:requires_battle_seed", op.member.id)),
                        )
                })
                .collect::<Vec<_>>();
            bail!("no_complete_operator: {}", reasons.join(", "))
        }
        Ok(out)
    }
    pub(super) fn poses(&self, s: &Stage, op: &Operator, b: &Budget) -> Result<Vec<Pose>> {
        let mut out = Vec::new();
        for (i, t) in s.board.tiles.iter().enumerate() {
            if t.deploy & op.tile == 0 {
                continue;
            }
            if b.should_stop() {
                bail!("interrupted")
            }
            let mut unique = [Mask::default(); 4];
            for (j, dir) in Facing::ALL.into_iter().enumerate() {
                let mask = s.board.mask(i as u16, dir, &op.range);
                if unique[..j].contains(&mask)
                    && op.traits.near_damage.is_none()
                    && !matches!(
                        op.skill,
                        Some(
                            crate::roster::Skill::Toggle { .. }
                                | crate::roster::Skill::Window { range: Some(_), .. }
                                | crate::roster::Skill::Window {
                                    forward_extend: 1..,
                                    ..
                                }
                        )
                    )
                {
                    continue;
                }
                unique[j] = mask;
                out.push(Pose {
                    cell: i as u16,
                    dir,
                    mask,
                });
            }
        }
        Ok(out)
    }
    pub(super) fn score_poses(
        &self,
        s: &Stage,
        op: &Operator,
        poses: &[Pose],
        b: &Budget,
    ) -> Result<Vec<(Pose, f32, f32)>> {
        let mut rows = Vec::new();
        for (j, &p) in poses.iter().enumerate() {
            if j & 63 == 0 && b.should_stop() {
                bail!("interrupted")
            }
            let mut value = 0.;
            let mut early = 0.;
            for cell in p.mask.cells() {
                let k = cell as usize;
                let weight = if op.effect.support() {
                    if s.board.tiles[k].deploy != 0 {
                        0.25
                    } else {
                        0.
                    }
                } else {
                    0.
                };
                let ground = self.ground[k];
                let air = if op.air || op.effect.support() {
                    self.air[k]
                } else {
                    0.
                };
                value += ground + air + weight;
                if ground + air > 0. {
                    early += self.first[k]
                }
            }
            if op.block > 0 && op.tile & 1 != 0 {
                value += self.ground[p.cell as usize] * (1.8 + f32::from(op.block));
                early += self.first[p.cell as usize] * 2.;
            }
            rows.push((p, value, early));
        }
        Ok(rows)
    }
}
