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
        if op.effect == Effect::Heal || self.air && !op.air {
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
        let dps = damage(op.attack, self.defense as i32, self.res as i32, op.effect) as f32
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
    pub(super) ground: [f32; MAX_CELLS],
    pub(super) air: [f32; MAX_CELLS],
    pub(super) first: [f32; MAX_CELLS],
    armor: Vec<f32>,
    pub(super) air_ratio: f32,
    pub(super) damage: f32,
}

impl Pressure {
    pub(super) fn build(s: &Stage, b: &Budget) -> Result<Self> {
        let mut p = Self {
            lanes: Vec::new(),
            ground: [0.; MAX_CELLS],
            air: [0.; MAX_CELLS],
            first: [0.; MAX_CELLS],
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
        p.air_ratio /= weight;
        p.damage /= weight;
        for w in &mut p.armor {
            *w /= weight
        }
        urgency.sort_unstable_by_key(|r| (r.0, r.1));
        for (i, (first, _, a)) in urgency.into_iter().enumerate() {
            if b.should_stop() {
                bail!("interrupted")
            }
            let t = &s.tracks[a.track];
            let e = &s.enemies[a.enemy];
            let value = (e.hp as f32).sqrt().min(350.);
            let table = if t.air { &mut p.air } else { &mut p.ground };
            let mut seen = Mask::default();
            for n in t.nodes.iter().rev().skip(1) {
                if n.cell == HIDDEN || seen.has(n.cell) {
                    continue;
                }
                seen.add(n.cell);
                let w = value * (0.55 + 0.45 / (1. + n.remaining as f32 / 4500.));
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
        let dps = if op.effect == Effect::Heal {
            op.attack as f32
        } else {
            self.armor
                .iter()
                .zip(&s.enemies)
                .map(|(w, e)| w * damage(op.attack, e.defense, e.res, op.effect) as f32)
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
        // Keep several Pareto ends for each mechanical role. Cheap openers
        // and high-defense blockers are not interchangeable with pure DPS.
        let mut groups = BTreeMap::new();
        for (i, op) in s.ops.iter().enumerate() {
            if b.should_stop() {
                bail!("interrupted")
            }
            let family = (
                op.tile,
                op.effect,
                op.air,
                op.aoe,
                op.income.is_some(),
                op.hits > 1,
                op.block >= 3,
            );
            groups
                .entry(family)
                .or_insert_with(Vec::new)
                .push((i, self.dps(s, op)));
        }
        let mut out = Vec::new();
        for mut row in groups.into_values() {
            let mut selected = Vec::new();
            for mode in 0..4 {
                let rank = |(i, dps): &(usize, f32)| {
                    let op = &s.ops[*i];
                    let reach = (op.range.len() as f32).sqrt();
                    let tank = op.defense as f32 + op.hp as f32 * 0.16;
                    let cost = op.cost as f32 + 2.;
                    match mode {
                        0 => dps * (1. + reach * 0.08),
                        1 => dps * (1. + reach * 0.1) / cost,
                        2 => tank * (1. + 0.12 * f32::from(op.block)),
                        _ => -cost + dps * 0.001,
                    }
                };
                row.sort_by(|a, b| rank(b).total_cmp(&rank(a)).then(a.0.cmp(&b.0)));
                for &(i, dps) in row.iter().take(if mode == 0 {
                    4
                } else if mode == 1 {
                    3
                } else {
                    1
                }) {
                    if !selected.contains(&i) {
                        selected.push(i);
                        out.push((i, dps))
                    }
                }
            }
        }
        out.sort_by_key(|row| row.0);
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
                if unique[..j].contains(&mask) {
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
                let weight = if op.effect == Effect::Heal {
                    if s.board.tiles[k].deploy != 0 {
                        0.25
                    } else {
                        0.
                    }
                } else {
                    0.
                };
                let ground = self.ground[k];
                let air = if op.air || op.effect == Effect::Heal {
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
            if value > 0. {
                rows.push((p, value, early))
            }
        }
        let mut shortlist = Vec::new();
        for emergency in [false, true] {
            let key = |r: &(Pose, f32, f32)| if emergency { r.2 } else { r.1 };
            rows.sort_by(|a, b| key(b).total_cmp(&key(a)));
            let mut occupied = Mask::default();
            for &r in rows.iter() {
                if occupied.has(r.0.cell) {
                    continue;
                }
                occupied.add(r.0.cell);
                if !shortlist
                    .iter()
                    .any(|v: &(Pose, f32, f32)| v.0.cell == r.0.cell && v.0.mask == r.0.mask)
                {
                    shortlist.push(r);
                }
                if occupied.cells().count() >= if emergency { 5 } else { 9 } {
                    break;
                }
            }
        }
        // Preserve poses covering an infrequent or isolated path even when
        // every global top-k placement clusters around the busiest exit.
        if op.effect != Effect::Heal {
            for l in &self.lanes {
                if l.air && !op.air {
                    continue;
                }
                if b.should_stop() {
                    bail!("interrupted")
                }
                let mut first = 0;
                let mut choice = None;
                for &r in &rows {
                    let n = r.0.mask.overlap(l.mask) * 2
                        + if !l.air && op.block >= l.block && l.mask.has(r.0.cell) {
                            6
                        } else {
                            0
                        };
                    if n > first {
                        first = n;
                        choice = Some(r)
                    }
                }
                if let Some(r) = choice
                    && !shortlist
                        .iter()
                        .any(|v: &(Pose, f32, f32)| v.0.cell == r.0.cell && v.0.mask == r.0.mask)
                {
                    shortlist.push(r)
                }
            }
        }
        Ok(shortlist)
    }
}
