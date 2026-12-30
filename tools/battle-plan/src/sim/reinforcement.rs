use super::*;
use crate::stage::enemy::{DeadSpawn, Spawning};
use frames::Flag;
use std::collections::BTreeSet;

mod objects;
mod support;
pub(super) use support::Afflictions;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Source {
    pub ordinal: usize,
    pub enemy: usize,
    track: usize,
    wave: usize,
}

impl Source {
    pub(super) fn new(e: &Target) -> Self {
        Self {
            ordinal: e.spawn.ordinal,
            enemy: e.spawn.enemy,
            track: e.spawn.track,
            wave: e.wave,
        }
    }

    pub(super) fn stamp(self, push: &mut impl FnMut(u64)) {
        for n in [self.ordinal, self.enemy, self.track, self.wave] {
            push(n as u64);
        }
    }
}

#[derive(Clone, Serialize)]
pub(super) struct Reinforcements {
    pub created: usize,
    required: usize,
    hangars: BTreeSet<u16>,
    pub tree_cells: BTreeSet<u16>,
    #[serde(skip)]
    has_shells: bool,
    requests: Vec<support::Request>,
    #[serde(skip)]
    enabled: bool,
    #[serde(skip)]
    has_fission: bool,
    #[serde(skip)]
    has_dead_spawn: bool,
    #[serde(skip)]
    has_cover: bool,
}

impl Reinforcements {
    pub fn new(s: &Stage) -> Self {
        Self {
            created: 0,
            required: 0,
            hangars: s.hangars.clone(),
            tree_cells: BTreeSet::new(),
            has_shells: s
                .enemies
                .iter()
                .any(|d| matches!(d.spawning, Some(Spawning::DropShell { .. }))),
            requests: Vec::new(),
            enabled: s
                .enemies
                .iter()
                .any(|d| d.spawning.is_some() || d.abilities.dead_spawn.is_some()),
            has_dead_spawn: s.enemies.iter().any(|d| d.abilities.dead_spawn.is_some()),
            has_fission: s
                .enemies
                .iter()
                .any(|d| matches!(d.spawning, Some(Spawning::Fractal { .. }))),
            has_cover: s.enemies.iter().any(|d| {
                matches!(
                    d.spawning,
                    Some(Spawning::Drone {
                        defense_bonus: Some(_),
                        ..
                    })
                )
            }),
        }
    }

    pub fn stamp(&self, push: &mut impl FnMut(u64)) {
        if self.enabled || !self.hangars.is_empty() {
            push(self.created as u64);
            push(self.required as u64);
            push(self.hangars.len() as u64);
            for &cell in &self.hangars {
                push(cell as u64);
            }
            push(self.tree_cells.len() as u64);
            for &cell in &self.tree_cells {
                push(cell as u64);
            }
            push(self.requests.len() as u64);
            for request in &self.requests {
                request.stamp(push);
            }
        }
    }
}

#[derive(Clone, Copy, Default, Serialize)]
pub(super) struct Escort {
    pub defense: i32,
    pub regen: f32,
}

#[derive(Clone, Default, Serialize)]
pub(super) struct State {
    parent: Option<usize>,
    root: Option<usize>,
    attacks: u32,
    hits: u32,
    pending: u32,
    expires: Option<u32>,
    decay: Option<u32>,
    airborne: bool,
    stationary: bool,
    destination: Option<Point>,
    pub tree: Option<u16>,
    shell: Option<objects::Shell>,
    attack_called: bool,
    defense_called: bool,
}

impl State {
    pub fn start(s: &Stage, index: usize, tick: u32) -> Option<Box<Self>> {
        let mut state = Self::default();
        let abilities = &s.enemies[index].abilities;
        if abilities.fragment.is_some() || abilities.dead_spawn.is_some() {
            return Some(Box::new(state));
        }
        match s.enemies[index].spawning? {
            Spawning::Fractal { lifetime, .. } => {
                state.expires = lifetime.map(|n| tick.saturating_add(n));
            }
            Spawning::Synut { interval, .. } => {
                state.decay = Some(tick.saturating_add(interval));
            }
            Spawning::Drone { lifetime, .. } => {
                state.airborne = true;
                state.expires = Some(tick.saturating_add(lifetime));
            }
            Spawning::Tree | Spawning::DiscardedShell => state.stationary = true,
            Spawning::DropShell { check_period, .. } => {
                state.shell = Some(objects::Shell::Waiting {
                    check: tick.saturating_add(check_period),
                    damaged: false,
                })
            }
            Spawning::GroundHit { .. } => return None,
            Spawning::Hangar { .. } => {}
        }
        Some(Box::new(state))
    }
}

impl Target {
    pub(super) fn air(&self, s: &Stage) -> bool {
        self.summons
            .as_ref()
            .filter(|d| d.stationary)
            .map_or(s.tracks[self.spawn.track].air, |d| d.airborne)
    }

    pub(super) fn stationary_summon(&self) -> bool {
        self.summons.as_ref().is_some_and(|d| d.stationary)
    }

    pub(super) fn required(&self, s: &Stage) -> bool {
        !s.enemies[self.spawn.enemy].not_count
            && !self.summons.as_ref().is_some_and(|d| {
                d.tree.is_some() || d.parent.is_some() && (d.stationary || self.spawn.unharmful)
            })
    }

    pub(super) fn stamp_support(&self, push: &mut impl FnMut(u64)) {
        if self.escort.defense != 0 || self.escort.regen != 0. {
            push(self.escort.defense as u64);
            push(self.escort.regen.to_bits() as u64);
        }
        if let Some(d) = &self.summons {
            push(d.parent.unwrap_or(usize::MAX) as u64);
            push(d.root.unwrap_or(usize::MAX) as u64);
            for n in [
                d.attacks,
                d.hits,
                d.pending,
                d.expires.unwrap_or(NEVER),
                d.decay.unwrap_or(NEVER),
            ] {
                push(n as u64);
            }
            push(
                u64::from(d.attack_called)
                    | u64::from(d.defense_called) << 1
                    | u64::from(d.airborne) << 2
                    | u64::from(d.stationary) << 3,
            );
            push(d.tree.unwrap_or(u16::MAX) as u64);
            push(d.shell.map_or(0, objects::Shell::stamp));
            push(d.destination.map_or(u64::MAX, |to| {
                (to.row.to_bits() as u64) << 32 | to.col.to_bits() as u64
            }));
        }
    }

    pub(super) fn damaged_summoner(&mut self, s: &Stage) {
        if let Some(objects::Shell::Waiting { damaged, .. }) =
            &mut self.summons.as_mut().unwrap().shell
        {
            *damaged = true;
            return;
        }
        if let Some(Spawning::Fractal {
            damage: Some(damage),
            ..
        }) = s.enemies[self.spawn.enemy].spawning
        {
            let state = self.summons.as_mut().unwrap();
            state.hits += 1;
            if state.hits == damage.threshold {
                state.hits = 0;
                state.pending = state.pending.saturating_add(damage.count);
            }
        }
    }
}

enum Route {
    Fractal(usize),
    Debris {
        index: usize,
        rule: DeadSpawn,
        delay: u32,
    },
    Ground(u16),
    Shell(u16),
    Air {
        from: u16,
        to: u16,
    },
}

impl World {
    pub(super) fn required_total(&self, s: &Stage) -> usize {
        s.required_total + self.reinforcements.required
    }

    pub(super) fn advance_reinforcements(&mut self, s: &Stage) -> Result<()> {
        if !self.reinforcements.enabled {
            return Ok(());
        }
        if self.tick == 0 {
            self.spawn_trees(s)?;
        }
        if self.reinforcements.has_shells {
            self.advance_shells(s)?;
        }
        self.dispatch(s)?;
        let boost = if self.reinforcements.created > 0 {
            self.support_speed(s)
        } else {
            1.
        };
        for e in &mut self.active {
            let Some(state) = &mut e.summons else {
                continue;
            };
            if e.hp <= 0 || e.pending_born.is_some() {
                continue;
            }
            if state.expires.is_some_and(|tick| tick <= self.tick) {
                self.triggered.add(Flag::SummonLifetime);
                e.hp = Hp::ZERO;
                record!(self.journal,"kind":"enemy_expired","unit":format!("e:{}",e.spawn.ordinal));
                continue;
            }
            if state.decay.is_some_and(|tick| tick <= self.tick)
                && let Some(Spawning::Synut {
                    interval, damage, ..
                }) = s.enemies[e.spawn.enemy].spawning
            {
                state.decay = Some(self.tick.saturating_add(interval));
                self.triggered.add(Flag::SynutPulse);
                let before = e.hp;
                e.hp = e.hp.loss(Hp::from(1).scaled(damage));
                record!(self.journal,"kind":"summon_decay","unit":format!("e:{}",e.spawn.ordinal),"amount":before-e.hp,"hp":e.hp);
            }
            if let Some(to) = state.destination
                && self.tick >= e.ready
                && self.tick >= e.stunned_until
            {
                self.triggered.add(Flag::DroneApproach);
                let speed = e.stats.speed * boost * if self.tick < e.slow_until { 0.2 } else { 1. };
                e.steer(s, to, speed, &mut self.triggered);
                if e.position.distance2(to) <= 0.05 * 0.05 {
                    e.summons.as_mut().unwrap().destination = None;
                    self.triggered.add(Flag::DroneArrival);
                    record!(self.journal,"kind":"air_arrival","unit":format!("e:{}",e.spawn.ordinal),"position":s.board.rc(to.cell(&s.board).unwrap()));
                }
            }
        }
        if self.reinforcements.has_cover {
            self.apply_cover(s);
        }
        Ok(())
    }

    fn summon_enemy(&mut self, s: &Stage, parent: Source, key: &str, route: Route) -> Result<()> {
        let id = s.rules.replace.get(key).map_or(key, String::as_str);
        let enemy = s
            .enemies
            .iter()
            .position(|e| e.id == id)
            .context("unregistered_enemy_summon")?;
        let ordinal = s.expected + self.reinforcements.created;
        // 保留排程的固定序号，运行时生成的实例使用其后的独立序号。
        let mut spawn = Spawn::summoned(ordinal, enemy, parent.track, true);
        let mut base = self.tick;
        let cell = match route {
            Route::Shell(cell) => {
                spawn.unharmful = false;
                cell
            }
            Route::Ground(cell) => cell,
            Route::Air { from, .. } => from,
            Route::Fractal(i) | Route::Debris { index: i, .. } => {
                let e = &self.active[i];
                spawn.unharmful = false;
                spawn.gate = e.spawn.gate;
                spawn.fragment = e.spawn.fragment;
                spawn.fragment_index = e.spawn.fragment_index;
                spawn.action_index = e.spawn.action_index;
                spawn.block_fragment = e.spawn.block_fragment;
                base = e.base;
                spawn.tick = self.tick.saturating_sub(base);
                if matches!(
                    route,
                    Route::Debris {
                        rule: DeadSpawn {
                            walk_only: false,
                            ..
                        },
                        ..
                    }
                ) {
                    e.position
                        .cell(&s.board)
                        .context("invalid_dead_spawn_cell")?
                } else {
                    s.board
                        .tiles
                        .iter()
                        .enumerate()
                        .filter(|(n, t)| {
                            t.walk
                                && !t.hole
                                && !t.obstacle
                                && !self.obstacles.active.contains_key(&(*n as u16))
                                && !self.barriers.contains_key(&(*n as u16))
                        })
                        .map(|(n, _)| n as u16)
                        .min_by(|&a, &b| {
                            e.position
                                .distance2(s.board.center(a))
                                .total_cmp(&e.position.distance2(s.board.center(b)))
                        })
                        .context("no_walkable_summon_position")?
                }
            }
        };
        let arrival = match route {
            Route::Debris { delay, .. } => self.tick.saturating_add(delay),
            _ => self.tick,
        };
        let mut e = timeline::target(
            s,
            spawn,
            parent.wave,
            base,
            arrival,
            Point::default(),
            self.units.len(),
        );
        if let (Some(clock), Some(rule)) = (self.danger, &s.rules.environment.danger) {
            e.danger_level(s, rule, clock.level)?;
        }
        let state = e
            .summons
            .as_mut()
            .context("unsupported_enemy_summon_replacement")?;
        state.parent = Some(parent.ordinal);
        match route {
            Route::Fractal(i) => {
                let owner = &self.active[i];
                state.root = Some(
                    owner
                        .summons
                        .as_ref()
                        .and_then(|d| d.root)
                        .unwrap_or(parent.ordinal),
                );
                e.hp = owner.hp.rescale(owner.stats.max_hp, e.stats.max_hp);
                e.detour = owner.detour.clone();
                e.node = owner.node;
                e.movement = e.next(s, e.ready);
                self.triggered.add(Flag::EnemyFission);
            }
            Route::Debris { index, .. } => {
                let owner = &self.active[index];
                e.detour = owner.detour.clone();
                e.node = owner.node;
                e.movement = e.next(s, e.ready);
                if arrival > self.tick {
                    e.pending_born = Some(arrival);
                    self.triggered.add(Flag::BornDelay);
                }
                self.triggered.add(Flag::Fragment);
                self.triggered.add(Flag::EnemyUnblockable);
                self.triggered.add(Flag::HitsOnly);
                record!(self.journal,"kind":"fragment_reserved","unit":format!("e:{ordinal}"),"parent":format!("e:{}",parent.ordinal),"due":arrival,"node":e.node);
            }
            Route::Shell(_) | Route::Ground(_) | Route::Air { .. } => {
                e.movement = NEVER;
                state.stationary = true;
                if let Route::Air { to, .. } = route {
                    state.destination = Some(s.board.center(to));
                    self.triggered.add(Flag::EnemyAir);
                } else if matches!(route, Route::Ground(_)) {
                    self.triggered.add(Flag::GroundHitSpawn);
                }
            }
        }
        let range = Point { row: 0.2, col: 0.2 };
        let offset = match route {
            Route::Fractal(_) => self.rng.scatter(ordinal, range),
            Route::Debris { rule, .. } => self.rng.scatter(
                ordinal,
                Point {
                    row: rule.offset_bound,
                    col: rule.offset_bound,
                },
            ),
            Route::Shell(_) => self.rng.runtime_scatter(ordinal, Point::default()),
            _ => self.rng.runtime_scatter(ordinal, range),
        };
        e.position = s.board.center(cell).translated(offset);
        self.triggered.add(Flag::Scatter);
        self.triggered.add(Flag::Spawn);
        self.spawned += 1;
        self.reinforcements.created += 1;
        self.reinforcements.required += usize::from(e.required(s));
        record!(self.journal,"kind":"spawn","unit":format!("e:{ordinal}"),"key":id,"wave":e.wave,"track":e.spawn.track,
            "parent":format!("e:{}",parent.ordinal),"position":s.board.rc(cell),"required":e.required(s));
        self.active.push(e);
        Ok(())
    }

    pub(super) fn ground_hit(&mut self, s: &Stage, source: Source, cell: u16) -> Result<()> {
        if let Some(Spawning::GroundHit { child }) = s.enemies[source.enemy].spawning
            && !s.board.tiles[cell as usize].no_ground_block
        {
            self.summon_enemy(s, source, child, Route::Ground(cell))?;
        }
        Ok(())
    }

    fn split(&mut self, s: &Stage, i: usize, key: &str, count: u32, limit: u32) -> Result<()> {
        let parent = Source::new(&self.active[i]);
        let present = self
            .active
            .iter()
            .filter(|e| e.hp > 0 && s.enemies[e.spawn.enemy].id == key)
            .count() as u32;
        for _ in 0..count.min(limit.saturating_sub(present)) {
            self.summon_enemy(s, parent, key, Route::Fractal(i))?;
        }
        Ok(())
    }

    pub(super) fn on_enemy_attack(&mut self, s: &Stage, i: usize) -> Result<()> {
        let e = &mut self.active[i];
        if let Some(rule) = s.enemies[e.spawn.enemy].abilities.dead_spawn
            && rule.decrement > 0
        {
            let state = e.summons.as_mut().unwrap();
            state.attacks = state.attacks.saturating_add(1);
        }
        if let Some(Spawning::Fractal { child, attack, .. }) = s.enemies[e.spawn.enemy].spawning {
            let state = e.summons.as_mut().unwrap();
            if state.attacks < attack.threshold {
                state.attacks += 1;
            } else {
                state.attacks = 0;
                self.split(s, i, child, attack.count, attack.limit)?;
            }
        }
        Ok(())
    }

    pub(super) fn resolve_dead_spawn(&mut self, s: &Stage) -> Result<()> {
        if !self.reinforcements.has_dead_spawn {
            return Ok(());
        }
        for index in 0..self.active.len() {
            let e = &self.active[index];
            if e.hp != 0
                || e.abilities.revive_until.is_some()
                || e.has_next_phase(s)
                || e.enters_hole(s)
            {
                continue;
            }
            let Some(rule) = s.enemies[e.spawn.enemy].abilities.dead_spawn else {
                continue;
            };
            let parent = Source::new(e);
            let attacks = e.summons.as_ref().unwrap().attacks;
            let count = rule
                .count
                .saturating_sub(attacks.saturating_mul(rule.decrement))
                .max(1);
            self.triggered.add(Flag::DeadSpawn);
            record!(self.journal,"kind":"dead_spawn","unit":format!("e:{}",parent.ordinal),"count":count,"child":rule.child,"attacks":attacks);
            for _ in 0..count {
                let delay = self.rng.fragment_delay(parent.ordinal, rule.random_delay)?;
                self.summon_enemy(s, parent, rule.child, Route::Debris { index, rule, delay })?;
            }
        }
        Ok(())
    }

    pub(super) fn resolve_fission(&mut self, s: &Stage) -> Result<()> {
        if !self.reinforcements.has_fission {
            return Ok(());
        }
        for i in 0..self.active.len() {
            let e = &mut self.active[i];
            if e.hp > 0
                && let Some(Spawning::Fractal {
                    child,
                    damage: Some(q),
                    ..
                }) = s.enemies[e.spawn.enemy].spawning
            {
                let pending = std::mem::take(&mut e.summons.as_mut().unwrap().pending);
                if pending > 0 {
                    self.split(s, i, child, pending, q.limit)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn remove_orphaned_fragments(&mut self, s: &Stage) {
        if !self.reinforcements.has_fission || self.reinforcements.created == 0 {
            return;
        }
        for i in 0..self.active.len() {
            let source = &self.active[i];
            if source.hp > 0
                || !matches!(
                    s.enemies[source.spawn.enemy].spawning,
                    Some(Spawning::Fractal {
                        damage: Some(_),
                        ..
                    })
                )
            {
                continue;
            }
            let root = source.spawn.ordinal;
            for e in &mut self.active {
                if e.hp > 0 && e.summons.as_ref().is_some_and(|st| st.root == Some(root)) {
                    self.triggered.add(Flag::EnemyParentLoss);
                    e.hp = Hp::ZERO;
                    record!(self.journal,"kind":"fractal_end","unit":format!("e:{}",e.spawn.ordinal),"parent":format!("e:{root}"));
                }
            }
        }
    }
}
