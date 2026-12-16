//! Anytime multi-start placement with lane-pressure features and repair from
//! replay failures. No stage names, solutions or per-character ID lists.
#[path = "repair.rs"]
mod repair;
use crate::{
    map::{Facing, HIDDEN, MAX_CELLS, Mask},
    roster::{Effect, FPS, Operator},
    sim::{ACTION_CAP, End, Observation, Outcome, Pick, Plan, World, damage},
    stage::{Spawn, Stage},
};
use anyhow::{Result, bail, ensure};
use dtnext_plan_stream::{Budget, Search, Step, Verdict};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Copy)]
struct Pose {
    cell: u16,
    dir: Facing,
    mask: Mask,
}
#[derive(Clone, Copy)]
struct OptionRow {
    pick: Pick,
    mask: Mask,
    value: f32,
    early: f32,
    powers: [f32; LANES],
}

const LANES: usize = 24;
#[derive(Clone)]
struct Lane {
    mask: Mask,
    air: bool,
    earliest: u32,
    count: usize,
    hp: f32,
    speed: f32,
    defense: f32,
    res: f32,
    block: u8,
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
    fn strength(&self, op: &Operator, pose: &Pose) -> f32 {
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
struct Pressure {
    lanes: Vec<Lane>,
    ground: [f32; MAX_CELLS],
    air: [f32; MAX_CELLS],
    first: [f32; MAX_CELLS],
    armor: Vec<f32>,
    air_ratio: f32,
    damage: f32,
}
impl Pressure {
    fn build(s: &Stage, b: &Budget) -> Result<Self> {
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
    fn dps(&self, s: &Stage, op: &Operator) -> f32 {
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
    fn rank(&self, s: &Stage, b: &Budget) -> Result<Vec<(usize, f32)>> {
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
    fn poses(&self, s: &Stage, op: &Operator, b: &Budget) -> Result<Vec<Pose>> {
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
    fn score_poses(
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

pub struct Prepared {
    pub stage: Stage,
    rows: Vec<OptionRow>,
    air: f32,
    threat: f32,
    lanes: Vec<Lane>,
}
impl Prepared {
    pub fn new(s: Stage, b: &Budget) -> Result<Self> {
        let p = Pressure::build(&s, b)?;
        let mut cached = BTreeMap::new();
        let mut rows = Vec::new();
        let mut max: f32 = 1.;
        let mut early: f32 = 1.;
        for (i, dps) in p.rank(&s, b)? {
            let op = &s.ops[i];
            let key = (
                &op.range,
                op.tile,
                op.air,
                op.block,
                op.effect == Effect::Heal,
            );
            if let std::collections::btree_map::Entry::Vacant(slot) = cached.entry(key) {
                let poses = p.poses(&s, op, b)?;
                slot.insert(p.score_poses(&s, op, &poses, b)?);
            }
            for &(pose, w, first) in &cached[&key] {
                let tank = if op.tile & 1 == 0 {
                    0.
                } else {
                    (op.defense.max(0) as f32 * 0.23 + op.hp as f32 * 0.035)
                        * f32::from(op.block).sqrt()
                };
                let power = dps + tank;
                let geo = w.sqrt() * power;
                let opening = first.sqrt() * power;
                if op.effect != Effect::Heal {
                    max = max.max(geo);
                    early = early.max(opening)
                }
                let mut powers = [0.; LANES];
                for (n, l) in p.lanes.iter().enumerate() {
                    powers[n] = l.strength(op, &pose)
                }
                rows.push(OptionRow {
                    pick: Pick {
                        op: i,
                        cell: pose.cell,
                        dir: pose.dir,
                    },
                    mask: pose.mask,
                    value: geo,
                    early: opening,
                    powers,
                });
            }
        }
        ensure!(!rows.is_empty(), "no_legal_placements");
        for r in &mut rows {
            r.value /= max;
            r.early /= early;
        }
        Ok(Self {
            stage: s,
            rows,
            air: p.air_ratio,
            threat: p.damage,
            lanes: p.lanes,
        })
    }
    pub fn placements(&self) -> usize {
        self.rows.len()
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn fraction(&mut self) -> f32 {
        (self.next() >> 40) as f32 / 16_777_216.
    }
}

struct Focus {
    mask: Mask,
    spawn: Spawn,
}
impl Focus {
    fn new(s: &Stage, outcome: &Outcome) -> Option<Self> {
        let leak = outcome.first_leak?;
        let spawn = *s
            .waves
            .iter()
            .flat_map(|w| w.spawns.iter())
            .find(|a| a.ordinal == leak.index)?;
        let mut mask = Mask::default();
        for n in s.tracks[spawn.track].nodes.iter().rev().skip(1) {
            if n.cell != HIDDEN {
                mask.add(n.cell)
            }
        }
        Some(Self { mask, spawn })
    }
}

struct Draft<'a> {
    prep: &'a Prepared,
    blocked: Mask,
    used: Vec<bool>,
    picks: Vec<Pick>,
    lanes: Mask,
    medics: Mask,
    frontline: Mask,
    occupied: Mask,
    heals: usize,
    ground: usize,
    income: usize,
    air: usize,
    arts: usize,
    target: usize,
    initial_dp: i32,
    cover: [f32; LANES],
    projected: u32,
}
impl<'a> Draft<'a> {
    fn start(prep: &'a Prepared, world: &World) -> Self {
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
                .saturating_sub(world.units.len()),
            initial_dp: world.dp,
            cover: [0.; LANES],
            projected: world.tick,
        };
        for u in world.units.iter().filter(|u| u.hp > 0) {
            d.add(u.pick, u.mask, false)
        }
        d
    }
    fn add(&mut self, p: Pick, mask: Mask, record: bool) {
        self.used[p.op] = true;
        self.blocked.add(p.cell);
        self.occupied.add(p.cell);
        let op = &self.prep.stage.ops[p.op];
        if op.effect == Effect::Heal {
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
    fn seed(&mut self, items: &[Pick]) {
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
    fn choose(&mut self, attempt: u32, focus: Option<&Focus>, rng: &mut Rng, b: &Budget) -> bool {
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
            let mut score = if op.effect == Effect::Heal {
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
                            as f32
                            / op.attack as f32;
                        v *= 1. + n.min(5.) * effective * 0.48;
                        if melee && !air && op.block >= enemy.block && f.mask.has(r.pick.cell) {
                            v *= 2.2
                        }
                    }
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

#[derive(Clone, Copy)]
pub struct Options {
    pub attempts: u32,
    pub seed: u64,
}
pub struct Job {
    prep: Arc<Prepared>,
    obs: Observation,
    world: World,
    opts: Options,
}
impl Job {
    pub fn prepared(&self) -> &Arc<Prepared> {
        &self.prep
    }
    pub fn new(prep: Arc<Prepared>, obs: Observation, opts: Options, b: &Budget) -> Result<Self> {
        ensure!(
            (1..=100_000).contains(&opts.attempts),
            "invalid_attempt_limit"
        );
        let world = World::observe(&prep.stage, &obs, b)?;
        Ok(Self {
            prep,
            obs,
            world,
            opts,
        })
    }
}
/// A single, bounded prefix checkpoint for a stream of related requests.
/// Older revisions never supply *future* actions here; they are suggestions
/// only in Engine and must independently pass strict replay. Divergent or
/// rewound inputs automatically use full prefix validation instead.
pub struct RollingInput {
    prep: Arc<Prepared>,
    latest: Option<(Observation, World)>,
}
impl RollingInput {
    pub fn new(prep: Arc<Prepared>) -> Self {
        Self { prep, latest: None }
    }
    pub fn reset(&mut self) {
        self.latest = None
    }
    pub fn job(&mut self, obs: Observation, opts: Options, b: &Budget) -> Result<Job> {
        ensure!(
            (1..=100_000).contains(&opts.attempts),
            "invalid_attempt_limit"
        );
        if b.should_stop() {
            bail!("interrupted")
        }
        let world = match &self.latest {
            Some((before, w)) => w.advance_observation(&self.prep.stage, before, &obs, b)?,
            None => World::observe(&self.prep.stage, &obs, b)?,
        };
        if b.should_stop() {
            bail!("interrupted")
        }
        self.latest = Some((obs.clone(), world.clone()));
        Ok(Job {
            prep: self.prep.clone(),
            obs,
            world,
            opts,
        })
    }
}

/// Near a local optimum, making the next leak later and killing one more
/// target are different objectives. Deep searches alternate neighborhoods;
/// global publication always uses the same strict replay and ordering.
const EPOCH: u32 = 512;
fn local_objective(out: &Outcome, epoch: u32, rank: u8) -> (u8, i64, i64, i64) {
    let first = out.first_leak.map_or(out.tick, |hit| hit.tick);
    let spare = out.first_leak.map_or(0, |hit| i64::from(hit.hp));
    let score = out.score();
    match epoch % 4 {
        0 => (rank, score, 0, 0),
        1 => (rank, i64::from(first / FPS), -spare, score),
        2 => (rank, out.kills as i64, -spare, score),
        _ => (rank, i64::from(out.lives), i64::from(first), score),
    }
}
pub struct Engine {
    job: Job,
    rng: Rng,
    root_seed: u64,
    attempt: u32,
    seen: HashSet<Vec<Pick>>,
    advice: repair::Advice,
    local: Option<(u8, i64, i64, i64)>,
    hint: Vec<Pick>,
    elite: Vec<Pick>,
    focus: Option<Focus>,
    best: std::cell::Cell<(u8, i64)>,
    exact: Option<Plan>,
    pub last_error: Option<String>,
    effective: usize,
}
/// Reuse timestamps only when the entire observed prefix matches. A fresh
/// digest and a *strict* replay still gate publication. Slot-filling an
/// unchanged prefix would gratuitously spend DP on an extra late operator.
fn continuation(old: &Plan, job: &Job) -> Option<Plan> {
    let before = &old.observation;
    let now = &job.obs;
    if old.outcome.end != End::Perfect
        || now.tick < before.tick
        || now.tick >= old.outcome.tick
        || now.disabled != before.disabled
        || now.blocked_tiles != before.blocked_tiles
        || now.dp.is_some()
        || !now.operator_hp.is_empty()
        || !now.enemy_hp.is_empty()
    {
        return None;
    }
    if !now.corrections_follow(before) {
        return None;
    }
    let a = old.actions.partition_point(|item| item.tick <= now.tick);
    let k = old.skills.partition_point(|item| item.tick <= now.tick);
    if !now
        .committed
        .iter()
        .eq(before.committed.iter().chain(&old.actions[..a]))
        || !now
            .skills
            .iter()
            .eq(before.skills.iter().chain(&old.skills[..k]))
    {
        return None;
    }
    Plan::create(
        &job.prep.stage,
        now,
        old.actions[a..].to_vec(),
        old.skills[k..].to_vec(),
        old.outcome.clone(),
    )
    .ok()
}
impl Engine {
    pub fn attempts(&self) -> u32 {
        self.attempt
    }
    pub fn build(job: Job, prior: Option<&Plan>, revision: u64) -> Self {
        let s = &job.prep.stage;
        let mut hint = Vec::new();
        let mut exact = None;
        let mut seed = job.opts.seed;
        if let Some(old) = prior
            && old.identity == s.identity
        {
            // Revalidate even for identical observations. Never reuse a score
            // (or an action) directly under another revision.
            if old.observation == job.obs
                && (old.outcome.end == End::Perfect || job.opts.attempts > 1)
            {
                exact = Some(old.clone())
            } else {
                exact = continuation(old, &job);
            }
            if old.outcome.end != End::Perfect && revision != 0 {
                // Different repeated short windows should explore different
                // branches. Static solves remain a pure function of the seed.
                seed ^= Rng(revision).next();
            }
            hint = exact
                .as_ref()
                .unwrap_or(old)
                .actions
                .iter()
                .filter(|a| !job.obs.committed.contains(a))
                .filter_map(|a| Pick::decode(a, s).ok())
                .collect();
        }
        Self {
            job,
            advice: repair::Advice::default(),
            local: None,
            rng: Rng(seed),
            root_seed: seed,
            attempt: 0,
            seen: HashSet::new(),
            hint,
            elite: Vec::new(),
            focus: None,
            best: std::cell::Cell::new((0, i64::MIN)),
            exact,
            last_error: None,
            effective: 0,
        }
    }
    fn propose(&mut self, b: &Budget) -> Vec<Pick> {
        let mut d = Draft::start(&self.job.prep, &self.job.world);
        let attempt = self.attempt % EPOCH;
        if self.attempt == 0 && !self.hint.is_empty() {
            d.seed(&self.hint);
            if d.picks.len() == self.hint.len() {
                return d.picks;
            }
        }
        if attempt >= 8
            && matches!(attempt % 8, 0 | 5)
            && let Some(f) = &self.focus
            && let Some(order) = self
                .advice
                .variant(&self.job, &self.elite, f, &mut self.rng, b)
        {
            return order;
        }
        if attempt >= 2 && !self.elite.is_empty() && attempt % 3 != 0 {
            let mut carry = self.elite.clone();
            let deployed = self
                .effective
                .max(1)
                .min(self.job.world.slots(&self.job.prep.stage).max(1))
                .min(carry.len());
            let pivot = self.rng.next() as usize % deployed;
            match attempt % 9 {
                1 => {
                    let other = self.rng.next() as usize % deployed;
                    carry.swap(pivot, other);
                    d.seed(&carry)
                }
                2 => {
                    carry.remove(pivot);
                    d.seed(&carry)
                }
                4 | 5 | 7 => {
                    // Local repair: keep both flanks of a strong schedule. Replace
                    // one deployment near the first leak, instead of repeatedly
                    // throwing away every later healer and blocker.
                    let old = carry.remove(pivot);
                    d.seed(&carry);
                    let occupied = d.picks.len();
                    if attempt % 9 == 4 {
                        d.used[old.op] = true
                    } else if attempt % 9 == 5 {
                        d.blocked.add(old.cell)
                    }
                    if d.choose(attempt, self.focus.as_ref(), &mut self.rng, b)
                        && d.picks.len() > occupied
                    {
                        let correction = d.picks.pop().unwrap();
                        d.picks.insert(pivot.min(occupied), correction);
                    }
                }
                _ => d.seed(&carry[..pivot]),
            }
        }
        let focus = if attempt % 3 == 0 {
            None
        } else {
            self.focus.as_ref()
        };
        // A deterministic opener is valuable for the default seed. A caller
        // requesting an alternative seed (including a counterexample round)
        // must be able to escape that opener even if the very first proposal
        // was perfect on one branch and failed on another.
        let profile = if attempt == 0 && (self.job.opts.seed != 0 || self.attempt > 0) {
            (self.rng.next() as u32).max(1)
        } else {
            attempt
        };
        while d.picks.len() < d.target && d.choose(profile, focus, &mut self.rng, b) {}
        d.picks
    }
    fn candidate(&mut self, order: Vec<Pick>, b: &Budget) -> Result<Option<Plan>> {
        let s = &self.job.prep.stage;
        let mut w = self.job.world.clone();
        let outcome = w.simulate(s, &order, b)?;
        let rank = match outcome.end {
            End::Perfect => 3,
            End::Cleared => 2,
            _ => 1,
        };
        let score = (rank, outcome.score());
        let epoch = (self.attempt - 1) / EPOCH;
        let objective = local_objective(&outcome, epoch, rank);
        // Exploration-only state is deliberately separate from the best
        // verified plan. It can be discarded without weakening a certificate.
        if (epoch == 0 && score > self.best.get())
            || (epoch > 0 && self.local.is_none_or(|old| objective > old))
        {
            self.local = Some(objective);
            self.effective = w.units[self.job.world.units.len()..]
                .iter()
                .take_while(|u| outcome.first_leak.is_none_or(|l| u.deployed <= l.tick))
                .count();
            self.focus = Focus::new(s, &outcome);
            self.advice =
                repair::Advice::capture(s, &self.job.world, &w, self.focus.as_ref(), &outcome);
            self.elite = order;
        }
        if score <= self.best.get() {
            return Ok(None);
        }
        let actions = w.units[self.job.world.units.len()..]
            .iter()
            .map(|u| u.pick.encode(u.deployed, s))
            .collect();
        let skills = w.activations[self.job.world.activations.len()..].to_vec();
        let plan = Plan::create(s, &self.job.obs, actions, skills, outcome)?;
        Ok(Some(plan))
    }
}
impl Search for Engine {
    type Plan = Plan;
    type Score = i64;
    fn step(&mut self, b: &Budget) -> Step<Plan> {
        if self.attempt >= self.job.opts.attempts || b.should_stop() {
            return Step::Exhausted;
        }
        if let Some(plan) = self.exact.take() {
            self.attempt += 1;
            // The prefix and the score still pass through verify(). The old
            // order only guides the next mutation if the first one is partial.
            self.effective = self.hint.len();
            self.elite = std::mem::take(&mut self.hint);
            self.focus = Focus::new(&self.job.prep.stage, &plan.outcome);
            return Step::Candidate(plan);
        }
        if self.attempt > 0 && self.attempt.is_multiple_of(EPOCH) {
            self.advice = repair::Advice::default();
            self.local = None;
            self.elite.clear();
            self.focus = None;
            self.effective = 0;
            self.rng = Rng(self.root_seed.wrapping_add(u64::from(self.attempt / EPOCH)));
            // Bound transposition memory even for 100k-candidate jobs.
            if self.seen.len() >= 8192 {
                self.seen.clear()
            }
        }
        let order = self.propose(b);
        self.attempt += 1;
        if b.should_stop() || !self.seen.insert(order.clone()) {
            return Step::Pending;
        }
        match self.candidate(order, b) {
            Ok(Some(p)) => Step::Candidate(p),
            Ok(None) => Step::Pending,
            Err(err) => {
                if !b.should_stop() {
                    self.last_error = Some(err.to_string())
                }
                Step::Pending
            }
        }
    }
    fn verify(&self, p: &Plan, b: &Budget) -> Verdict<i64> {
        if p.check_job(&self.job.prep.stage, &self.job.obs, &self.job.world, b)
            .is_err()
        {
            return Verdict::Reject;
        }
        let score = p.outcome.score();
        self.best.set((
            match p.outcome.end {
                End::Perfect => 3,
                End::Cleared => 2,
                _ => 1,
            },
            score,
        ));
        match p.outcome.end {
            End::Perfect => Verdict::Perfect(score),
            End::Cleared => Verdict::Complete(score),
            _ => Verdict::Partial(score),
        }
    }
}
