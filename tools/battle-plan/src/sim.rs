//! Deterministic, discrete-event model. The optimizer proposes an order only;
//! this simulator schedules legal timestamps, then a fresh strict replay checks
//! the published timestamps without searching, rescheduling or dropping an action.
use crate::{
    map::{Facing, HIDDEN, Mask},
    roster::{Effect, FPS, Skill},
    source::Identity,
    stage::{MAX_TIME, Spawn, Stage, Timing, move_frames},
};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::resources::sha256;
use dtnext_plan_stream::Budget;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[path = "combat.rs"]
mod combat;

const NEVER: u32 = u32::MAX;
const MAX_EVENTS: u32 = 1_000_000;
pub const ACTION_CAP: usize = 64;
const MAX_ACTIVATIONS: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Activation {
    pub tick: u32,
    pub operator: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Deploy {
    pub tick: u32,
    pub operator: String,
    pub row: i16,
    pub col: i16,
    pub facing: Facing,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Correction {
    pub tick: u32,
    pub dp: Option<i32>,
    pub operator_hp: BTreeMap<String, i32>,
    pub enemy_hp: BTreeMap<usize, i32>,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Observation {
    /// Checkpoints bind to their precise roster, release, map and scenario.
    /// Loose, hand-authored observations can omit this field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
    pub history: Vec<Correction>,
    pub tick: u32,
    pub dp: Option<i32>,
    pub committed: Vec<Deploy>,
    pub skills: Vec<Activation>,
    pub disabled: Vec<String>,
    pub blocked_tiles: Vec<(i16, i16)>,
    pub operator_hp: BTreeMap<String, i32>,
    /// Stable spawn ordinal (wave, fragment, action, within-action index)
    /// before the time sort. Corrections apply only to currently alive entities.
    pub enemy_hp: BTreeMap<usize, i32>,
}

impl Observation {
    /// True iff all state-changing corrections in the prior observation have
    /// been promoted into the new history at their exact original ticks, with
    /// no additional state changes. The current correction is applied later.
    pub(crate) fn corrections_follow(&self, before: &Self) -> bool {
        let now = self;
        let has_change =
            before.dp.is_some() || !before.operator_hp.is_empty() || !before.enemy_hp.is_empty();
        // An observer is allowed to send empty samples or rotate a window of
        // them. They are retained (and validated) in the new observation, but
        // they do not constitute a state correction or invalidate a suffix.
        let changed = |c: &&crate::sim::Correction| {
            c.dp.is_some() || !c.operator_hp.is_empty() || !c.enemy_hp.is_empty()
        };
        let mut history = now.history.iter().filter(changed);
        for c in before.history.iter().filter(changed) {
            if history.next() != Some(c) {
                return false;
            }
        }
        if has_change {
            let Some(c) = history.next() else {
                return false;
            };
            if c.tick != before.tick
                || c.dp != before.dp
                || c.operator_hp != before.operator_hp
                || c.enemy_hp != before.enemy_hp
            {
                return false;
            }
        }
        if history.next().is_some() {
            return false;
        }
        true
    }
    fn validate(&self, s: &Stage) -> Result<()> {
        let o = self;
        ensure!(
            o.identity.as_ref().is_none_or(|id| id == &s.identity),
            "observation_identity_mismatch"
        );
        ensure!(
            o.tick <= s.rules.timeout.min(MAX_TIME),
            "observation_out_of_bounds"
        );
        ensure!(
            o.skills.len() <= MAX_ACTIVATIONS
                && o.committed.len() <= s.rules.squad.min(ACTION_CAP)
                && o.disabled.len() <= s.ops.len()
                && o.blocked_tiles.len() <= s.board.tiles.len()
                && o.operator_hp.len() <= s.rules.squad
                && o.enemy_hp.len() <= s.expected,
            "observation_too_large"
        );
        ensure!(o.history.len() <= 1024, "history_too_large");
        ensure!(
            o.history.windows(2).all(|p| p[0].tick < p[1].tick)
                && o.history.last().is_none_or(|c| c.tick < o.tick),
            "history_not_strictly_increasing"
        );
        ensure!(
            o.committed.windows(2).all(|p| p[0].tick < p[1].tick)
                && o.committed.last().is_none_or(|c| c.tick <= o.tick),
            "non_monotonic_action"
        );
        ensure!(
            o.skills.windows(2).all(|p| p[0].tick < p[1].tick)
                && o.skills.last().is_none_or(|c| c.tick <= o.tick),
            "non_monotonic_skill"
        );
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pick {
    pub op: usize,
    pub cell: u16,
    pub dir: Facing,
}

impl Pick {
    pub fn decode(a: &Deploy, s: &Stage) -> Result<Self> {
        Ok(Self {
            op: s
                .ops
                .iter()
                .position(|o| o.member.id == a.operator)
                .context("unknown_or_ineligible_operator")?,
            cell: s
                .board
                .cell(a.row, a.col)
                .context("invalid_deployment_coordinates")?,
            dir: a.facing,
        })
    }
    pub fn encode(self, tick: u32, s: &Stage) -> Deploy {
        let (row, col) = s.board.rc(self.cell);
        Deploy {
            tick,
            operator: s.ops[self.op].member.id.clone(),
            row,
            col,
            facing: self.dir,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Perfect,
    Cleared,
    Defeat,
    Timeout,
    Stalled,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Incident {
    pub tick: u32,
    pub index: usize,
    pub hp: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub end: End,
    pub tick: u32,
    pub expected: usize,
    pub spawned: usize,
    pub kills: usize,
    pub leaked: usize,
    pub lives: i32,
    pub deaths: usize,
    pub dp: i32,
    pub first_leak: Option<Incident>,
    pub first_death: Option<Incident>,
    pub events: u32,
    pub trace: String,
}
impl Outcome {
    pub fn score(&self) -> i64 {
        let survival = i64::from(self.lives.max(0));
        // Verdict class (perfect / clears / attempts) is compared before score.
        // Within partial results prefer passing later gates and fewer losses.
        self.kills as i64 * 1_000_000_000 + self.spawned as i64 * 1_000_000 + survival * 10_000_000
            - self.deaths as i64 * 100_000
            + i64::from(self.first_leak.map_or(self.tick, |i| i.tick))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub identity: Identity,
    pub observation: Observation,
    /// Future actions only. Already-committed input is replayed exactly once.
    pub actions: Vec<Deploy>,
    pub skills: Vec<Activation>,
    pub outcome: Outcome,
    pub fingerprint: String,
}
impl Plan {
    pub fn create(
        s: &Stage,
        obs: &Observation,
        actions: Vec<Deploy>,
        skills: Vec<Activation>,
        outcome: Outcome,
    ) -> Result<Self> {
        let mut p = Self {
            identity: s.identity.clone(),
            observation: obs.clone(),
            actions,
            skills,
            outcome,
            fingerprint: String::new(),
        };
        p.fingerprint = p.digest()?;
        Ok(p)
    }
    fn digest(&self) -> Result<String> {
        Ok(sha256(&serde_json::to_vec(&(
            &self.identity,
            &self.observation,
            &self.actions,
            &self.skills,
            &self.outcome,
        ))?))
    }
    /// Turn a verified suffix into a new prefix. Prior state corrections stay
    /// at their original ticks; moving a correction forward changes the battle.
    pub fn checkpoint(&self, s: &Stage, tick: u32, b: &Budget) -> Result<Observation> {
        self.check(s, b)?;
        let mut next = self.observation.clone();
        next.identity = Some(self.identity.clone());
        ensure!(
            tick >= next.tick && tick < self.outcome.tick,
            "checkpoint_outside_live_interval"
        );
        if tick == next.tick {
            return Ok(next);
        }
        if next.dp.is_some() || !next.operator_hp.is_empty() || !next.enemy_hp.is_empty() {
            next.history.push(Correction {
                tick: next.tick,
                dp: next.dp.take(),
                operator_hp: std::mem::take(&mut next.operator_hp),
                enemy_hp: std::mem::take(&mut next.enemy_hp),
            });
        }
        next.committed
            .extend(self.actions.iter().take_while(|a| a.tick <= tick).cloned());
        next.skills
            .extend(self.skills.iter().take_while(|a| a.tick <= tick).cloned());
        next.tick = tick;
        World::observe(s, &next, b)?;
        Ok(next)
    }
    pub fn check(&self, s: &Stage, b: &Budget) -> Result<()> {
        ensure!(self.identity == s.identity, "plan_identity_mismatch");
        ensure!(
            self.fingerprint == self.digest()?,
            "plan_fingerprint_mismatch"
        );
        let w = World::observe(s, &self.observation, b)?;
        self.check_suffix(s, w, b)
    }
    /// Job::new has already strictly replayed the committed prefix before
    /// accepting the immutable observation. Every new proposal still needs a
    /// fresh timestamp-by-timestamp replay of the entire uncommitted suffix.
    pub(crate) fn check_job(
        &self,
        s: &Stage,
        obs: &Observation,
        world: &World,
        b: &Budget,
    ) -> Result<()> {
        ensure!(
            &self.observation == obs && self.identity == s.identity,
            "plan_identity_mismatch"
        );
        ensure!(
            self.fingerprint == self.digest()?,
            "plan_fingerprint_mismatch"
        );
        self.check_suffix(s, world.clone(), b)
    }
    fn check_suffix(&self, s: &Stage, mut w: World, b: &Budget) -> Result<()> {
        let outcome = w.replay(s, &self.actions, &self.skills, b)?;
        ensure!(self.outcome == outcome, "replay_outcome_mismatch");
        Ok(())
    }
}

#[derive(Clone)]
pub struct Unit {
    pub pick: Pick,
    pub mask: Mask,
    pub hp: i32,
    used: u8,
    ready: u32,
    income: u32,
    pub deployed: u32,
    skill_ready: u32,
    until: u32,
    sp: u32,
    drone_target: Option<usize>,
    drone_stacks: u8,
}
#[derive(Clone)]
struct Target {
    spawn: Spawn,
    wave: usize,
    base: u32,
    node: usize,
    hp: i32,
    ready: u32,
    movement: u32,
    blocked: Option<usize>,
    regen_remainder: i64,
}
impl Target {
    fn cell(&self, s: &Stage) -> u16 {
        s.tracks[self.spawn.track].nodes[self.node].cell
    }
    fn next(&self, s: &Stage, t: u32) -> u32 {
        let Some(p) = s.tracks[self.spawn.track].nodes.get(self.node + 1) else {
            return t;
        };
        match p.after {
            Timing::Travel(d) => t.saturating_add(move_frames(d, &s.enemies[self.spawn.enemy])),
            Timing::Wait(n) => t.saturating_add(n),
            Timing::Play(n) => t.max(n),
            Timing::Wave(n) => t.max(self.base.saturating_add(n)),
            Timing::Fragment(n) => t.max(
                self.base
                    .saturating_add(self.spawn.fragment)
                    .saturating_add(n),
            ),
            Timing::Jump => t,
        }
    }
}

/// A tiny sparse trace for the workshop, disabled during candidate search.
#[derive(Clone, Default)]
pub(crate) struct Review {
    pub dp: BTreeMap<u32, Option<i32>>,
    pub occupied: BTreeMap<u32, Vec<(i16, i16)>>,
}

#[derive(Clone)]
pub struct World {
    pub tick: u32,
    pub dp: i32,
    pub lives: i32,
    pub units: Vec<Unit>,
    pub activations: Vec<Activation>,
    pub disabled: Vec<bool>,
    pub blocked: Mask,
    active: Vec<Target>,
    wave: usize,
    base: u32,
    cursor: usize,
    events: u32,
    kills: usize,
    spawned: usize,
    leaked: usize,
    deaths: usize,
    first_leak: Option<Incident>,
    /// Actual resources at the first leak, before commands on that frame.
    /// Kept out of the signed Outcome for old-plan compatibility.
    pub(crate) leak_resources: Option<(i32, usize, u16)>,
    pub(crate) review: Option<Box<Review>>,
    first_death: Option<Incident>,
    trace: u64,
}

#[derive(Debug, Serialize)]
pub struct View {
    tick: u32,
    dp: i32,
    lives: i32,
    spawned: usize,
    kills: usize,
    leaked: usize,
    units: Vec<(Deploy, i32)>,
    enemies: Vec<ViewTarget>,
}
#[derive(Debug, Serialize)]
struct ViewTarget {
    ordinal: usize,
    id: String,
    hp: i32,
    position: Option<(i16, i16)>,
}

pub fn damage(atk: i32, def: i32, res: i32, effect: Effect) -> i32 {
    if atk <= 0 {
        return 0;
    }
    let x = i64::from(atk);
    let raw = match effect {
        Effect::Physical => x - i64::from(def.max(0)),
        Effect::Arts => x * (100 - i64::from(res.clamp(0, 100))) / 100,
        Effect::Heal => x,
    };
    raw.max((x + 19) / 20) as i32
}

enum Commands<'a> {
    Draft(&'a [Pick]),
    Fixed(&'a [Deploy], &'a [Activation]),
}

impl World {
    pub fn observe(s: &Stage, o: &Observation, b: &Budget) -> Result<Self> {
        o.validate(s)?;
        let mut w = Self {
            tick: 0,
            dp: s.rules.dp,
            lives: s.rules.hp,
            units: Vec::with_capacity(s.rules.squad.min(ACTION_CAP)),
            activations: Vec::new(),
            disabled: vec![false; s.ops.len()],
            blocked: Mask::default(),
            active: Vec::new(),
            wave: 0,
            base: 0,
            cursor: 0,
            events: 0,
            kills: 0,
            spawned: 0,
            leaked: 0,
            deaths: 0,
            first_leak: None,
            leak_resources: None,
            review: None,
            first_death: None,
            trace: 0xcbf2_9ce4_8422_2325,
        };
        let (mut actions, mut skills) = (&o.committed[..], &o.skills[..]);
        for correction in &o.history {
            // Passive samples carry no state change, but still passed the
            // same monotonicity and size checks as a real correction.
            if correction.dp.is_none()
                && correction.operator_hp.is_empty()
                && correction.enemy_hp.is_empty()
            {
                continue;
            }
            let (prefix, tail) =
                actions.split_at(actions.partition_point(|a| a.tick <= correction.tick));
            let (used, rest) =
                skills.split_at(skills.partition_point(|a| a.tick <= correction.tick));
            w.run(s, Commands::Fixed(prefix, used), Some(correction.tick), b)?;
            ensure!(
                w.tick == correction.tick && w.ended(s).is_none(),
                "correction_after_battle"
            );
            w.correct(
                s,
                correction.dp,
                &correction.operator_hp,
                &correction.enemy_hp,
                b,
            )?;
            actions = tail;
            skills = rest;
        }
        w.complete_observation(s, o, actions, skills, b)
    }

    /// Incremental prefix validation only: never skip verification of a new
    /// future plan. The caller holds both observations on one immutable stage.
    pub(crate) fn advance_observation(
        &self,
        s: &Stage,
        before: &Observation,
        o: &Observation,
        b: &Budget,
    ) -> Result<Self> {
        if before == o {
            return Ok(self.clone());
        }
        if o.tick <= before.tick
            || !before.disabled.is_empty()
            || !before.blocked_tiles.is_empty()
            || !o.committed.starts_with(&before.committed)
            || !o.skills.starts_with(&before.skills)
            || !o.corrections_follow(before)
        {
            return Self::observe(s, o, b);
        }
        o.validate(s)?;
        let actions = &o.committed[before.committed.len()..];
        let skills = &o.skills[before.skills.len()..];
        if actions.first().is_some_and(|a| a.tick <= before.tick)
            || skills.first().is_some_and(|a| a.tick <= before.tick)
        {
            return Self::observe(s, o, b);
        }
        self.clone().complete_observation(s, o, actions, skills, b)
    }
    fn complete_observation(
        self,
        s: &Stage,
        o: &Observation,
        actions: &[Deploy],
        skills: &[Activation],
        b: &Budget,
    ) -> Result<Self> {
        let mut w = self;
        w.run(s, Commands::Fixed(actions, skills), Some(o.tick), b)?;
        ensure!(
            w.tick == o.tick && w.ended(s).is_none(),
            "observation_after_battle"
        );
        w.correct(s, o.dp, &o.operator_hp, &o.enemy_hp, b)?;
        for id in &o.disabled {
            let idx = s
                .ops
                .iter()
                .position(|v| v.member.id == *id)
                .context("unknown_disabled_operator")?;
            ensure!(!w.disabled[idx], "duplicate_or_committed_operator");
            w.disabled[idx] = true;
        }
        for &(row, col) in &o.blocked_tiles {
            let cell = s
                .board
                .cell(row, col)
                .context("observation_tile_out_of_bounds")?;
            ensure!(
                !w.blocked.has(cell) && !w.occupied(cell),
                "duplicate_or_occupied_tile"
            );
            w.blocked.add(cell);
        }
        Ok(w)
    }
    fn correct(
        &mut self,
        s: &Stage,
        dp: Option<i32>,
        ally: &BTreeMap<String, i32>,
        foe: &BTreeMap<usize, i32>,
        b: &Budget,
    ) -> Result<()> {
        if let Some(dp) = dp {
            ensure!(
                (0..=s.rules.cap).contains(&dp),
                "observation_dp_out_of_bounds"
            );
            self.dp = dp;
        }
        ensure!(
            ally.len() <= s.rules.squad && foe.len() <= s.expected,
            "correction_too_large"
        );
        for (id, &hp) in ally {
            let u = self
                .units
                .iter_mut()
                .find(|u| s.ops[u.pick.op].member.id == *id && u.hp > 0)
                .context("unknown_active_operator")?;
            ensure!(
                hp > 0 && hp <= s.ops[u.pick.op].hp,
                "operator_hp_out_of_bounds"
            );
            u.hp = hp;
        }
        for (&ordinal, &hp) in foe {
            if b.should_stop() {
                bail!("interrupted")
            }
            let e = self
                .active
                .iter_mut()
                .find(|v| v.spawn.ordinal == ordinal)
                .context("unknown_active_spawn")?;
            ensure!(
                hp > 0 && hp <= s.enemies[e.spawn.enemy].hp,
                "enemy_hp_out_of_bounds"
            );
            e.hp = hp;
        }
        Ok(())
    }
    pub fn slots(&self, s: &Stage) -> usize {
        s.rules.limit.saturating_sub(self.units.len() - self.deaths)
    }
    pub fn view(&self, s: &Stage) -> View {
        View {
            tick: self.tick,
            dp: self.dp,
            lives: self.lives,
            spawned: self.spawned,
            kills: self.kills,
            leaked: self.leaked,
            units: self
                .units
                .iter()
                .map(|u| (u.pick.encode(u.deployed, s), u.hp))
                .collect(),
            enemies: self
                .active
                .iter()
                .map(|e| ViewTarget {
                    ordinal: e.spawn.ordinal,
                    id: s.enemies[e.spawn.enemy].id.clone(),
                    hp: e.hp,
                    position: (e.cell(s) != HIDDEN).then(|| s.board.rc(e.cell(s))),
                })
                .collect(),
        }
    }
    pub fn simulate(&mut self, s: &Stage, picks: &[Pick], b: &Budget) -> Result<Outcome> {
        self.run(s, Commands::Draft(picks), None, b)?
            .context("missing_result")
    }
    pub fn replay(
        &mut self,
        s: &Stage,
        actions: &[Deploy],
        skills: &[Activation],
        b: &Budget,
    ) -> Result<Outcome> {
        ensure!(
            skills.len() + self.activations.len() <= MAX_ACTIVATIONS
                && actions.len() + self.units.len() <= s.rules.squad.min(ACTION_CAP),
            "squad_overflow"
        );
        self.run(s, Commands::Fixed(actions, skills), None, b)?
            .context("missing_result")
    }
    fn ended(&self, s: &Stage) -> Option<End> {
        if self.lives <= 0 {
            return Some(End::Defeat);
        }
        if self.wave == s.waves.len() && self.active.is_empty() && self.tick >= self.base {
            return Some(if self.leaked == 0 && self.kills == s.expected {
                End::Perfect
            } else {
                End::Cleared
            });
        }
        if self.tick >= s.rules.timeout.min(MAX_TIME) {
            return Some(End::Timeout);
        }
        None
    }
    fn outcome(&self, s: &Stage, end: End) -> Outcome {
        Outcome {
            end,
            tick: self.tick,
            expected: s.expected,
            spawned: self.spawned,
            kills: self.kills,
            leaked: self.leaked,
            lives: self.lives,
            deaths: self.deaths,
            dp: self.dp,
            first_leak: self.first_leak,
            first_death: self.first_death,
            events: self.events,
            trace: format!("{:016x}", self.trace),
        }
    }
    fn occupied(&self, cell: u16) -> bool {
        self.units.iter().any(|u| u.hp > 0 && u.pick.cell == cell)
    }
    fn free(&self, s: &Stage) -> bool {
        self.units.len() < s.rules.squad.min(ACTION_CAP)
            && self.units.len() - self.deaths < s.rules.limit
    }
    fn grant(&mut self, s: &Stage, n: i32) {
        self.dp = self.dp.saturating_add(n).min(s.rules.cap);
    }
    fn affordable(&self, s: &Stage, p: Pick) -> u32 {
        if !self.free(s) || self.occupied(p.cell) {
            return NEVER;
        }
        let gap = s.ops[p.op].cost - self.dp;
        if gap <= 0 {
            return self.tick.saturating_add(1);
        }
        (self.tick / s.rules.interval)
            .saturating_add(gap as u32)
            .saturating_mul(s.rules.interval)
    }
    fn deploy(&mut self, s: &Stage, p: Pick) -> Result<()> {
        let op = &s.ops[p.op];
        ensure!(self.free(s), "deployment_limit");
        ensure!(!self.disabled[p.op], "operator_reused_or_disabled");
        ensure!(
            !self.blocked.has(p.cell)
                && !self.occupied(p.cell)
                && op.tile & s.board.tiles[p.cell as usize].deploy != 0,
            "illegal_tile"
        );
        ensure!(op.cost <= self.dp, "insufficient_dp");
        if let Some(log) = self.review.as_mut() {
            log.occupied.insert(self.tick,self.units.iter().filter(|op|op.hp>0)
                .map(|u|s.board.rc(u.pick.cell)).collect());
        }
        self.dp -= op.cost;
        self.disabled[p.op] = true;
        self.units.push(Unit {
            pick: p,
            mask: s.board.mask(p.cell, p.dir, &op.range),
            hp: op.hp,
            used: 0,
            ready: self.tick.saturating_add(1),
            income: op
                .income
                .as_ref()
                .map_or(NEVER, |i| self.tick.saturating_add(i.first.max(1))),
            deployed: self.tick,
            until: 0,
            drone_target: None,
            drone_stacks: 0,
            skill_ready: match op.skill {
                Some(Skill::Window { first, .. }) => self.tick + first.max(1),
                _ => NEVER,
            },
            sp: match op.skill {
                Some(Skill::Strike { initial, .. }) => initial,
                _ => 0,
            },
        });
        Ok(())
    }
    fn wave_event(&self, s: &Stage) -> u32 {
        let Some(w) = s.waves.get(self.wave) else {
            return if self.base > self.tick {
                self.base
            } else {
                NEVER
            };
        };
        if let Some(a) = w.spawns.get(self.cursor) {
            return self.base.saturating_add(a.tick);
        }
        let last = self.base.saturating_add(w.earliest);
        if self
            .active
            .iter()
            .any(|e| e.wave == self.wave && e.spawn.gate)
        {
            w.max_wait.map_or(NEVER, |n| last.saturating_add(n))
        } else {
            last
        }
    }
    fn spawn(&mut self, s: &Stage, b: &Budget) -> Result<()> {
        while self.wave < s.waves.len() && self.wave_event(s) <= self.tick {
            if b.should_stop() {
                bail!("interrupted")
            }
            let w = &s.waves[self.wave];
            if let Some(&a) = w.spawns.get(self.cursor) {
                self.cursor += 1;
                self.spawned += 1;
                let mut e = Target {
                    spawn: a,
                    wave: self.wave,
                    base: self.base,
                    node: 0,
                    hp: s.enemies[a.enemy].hp,
                    ready: self.tick,
                    movement: self.tick,
                    blocked: None,
                    regen_remainder: 0,
                };
                e.movement = e.next(s, self.tick);
                self.active.push(e);
            } else {
                self.wave += 1;
                self.cursor = 0;
                self.base = self.tick.saturating_add(w.post);
            }
        }
        Ok(())
    }
    fn next_time(&self, s: &Stage) -> u32 {
        let mut t = self.wave_event(s).min(s.rules.timeout).min(MAX_TIME);
        if self.activations.last().is_some_and(|a| a.tick == self.tick) {
            t = t.min(self.tick + 1)
        }
        for u in &self.units {
            if u.hp == 0 {
                continue;
            }
            t = t.min(u.income);
            if u.skill_ready > self.tick {
                t = t.min(u.skill_ready)
            }
            if u.ready > self.tick {
                t = t.min(u.ready)
            }
        }
        for e in &self.active {
            if e.blocked.is_none() {
                t = t.min(e.movement)
            }
            if e.ready > self.tick {
                t = t.min(e.ready)
            }
            if s.enemies[e.spawn.enemy].regeneration != 0 {
                t = t.min((self.tick / FPS + 1) * FPS)
            }
        }
        t.max(self.tick.saturating_add(1))
    }
    fn advance(&mut self, s: &Stage, t: u32, b: &Budget) -> Result<()> {
        let delta = t - self.tick;
        let gains = t / s.rules.interval - self.tick / s.rules.interval;
        if delta>1 && let Some(log)=&mut self.review {
            // Between scheduled events there is only passive income. Sampling
            // these instants must not introduce additional combat turns.
            for (&sample,amount) in log.dp.range_mut((self.tick+1)..t) {
                let gains = sample / s.rules.interval - self.tick / s.rules.interval;
                *amount = Some(self.dp.saturating_add(gains as i32).min(s.rules.cap));
            }
        }
        self.tick = t;
        self.grant(s, gains as i32);
        for u in &mut self.units {
            if u.hp == 0 || u.income > t {
                continue;
            }
            if let Some(i) = &s.ops[u.pick.op].income {
                self.dp = (self.dp + i.amount).min(s.rules.cap);
                u.income = t.saturating_add(i.every);
            }
        }
        if let Some(amount)=self.review.as_mut().and_then(|log|log.dp.get_mut(&t)) {
            *amount=Some(self.dp);
        }
        for (i, e) in self.active.iter_mut().enumerate() {
            if i != 0 && i & 127 == 0 && b.should_stop() {
                bail!("interrupted")
            }
            let def = &s.enemies[e.spawn.enemy];
            if def.regeneration != 0 {
                let value = e.regen_remainder + i64::from(def.regeneration) * i64::from(delta);
                e.hp =
                    (i64::from(e.hp) + value / i64::from(FPS)).clamp(0, i64::from(def.hp)) as i32;
                e.regen_remainder = if e.hp == def.hp && value > 0 {
                    0
                } else {
                    value % i64::from(FPS)
                };
            }
            if e.blocked.is_some() {
                e.movement = e.movement.saturating_add(delta)
            }
        }
        self.spawn(s, b)?;
        for e in &mut self.active {
            if e.blocked.is_some() || e.hp <= 0 {
                continue;
            }
            let track = &s.tracks[e.spawn.track];
            while e.movement <= t && e.node + 1 < track.nodes.len() {
                e.node += 1;
                e.movement = e.next(s, t);
            }
            if e.node + 1 == track.nodes.len() {
                self.leaked += 1;
                self.lives = self.lives.saturating_sub(s.enemies[e.spawn.enemy].life);
                self.leak_resources.get_or_insert((
                    self.dp,
                    s.rules.limit.saturating_sub(self.units.len() - self.deaths),
                    e.cell(s),
                ));
                self.first_leak.get_or_insert(Incident {
                    tick: t,
                    index: e.spawn.ordinal,
                    hp: e.hp,
                });
                e.hp = -1;
            }
        }
        self.active.retain(|e| e.hp >= 0);
        Ok(())
    }
    fn block(&mut self, s: &Stage) {
        for e in &mut self.active {
            if e.blocked.is_some() || s.tracks[e.spawn.track].air || e.hp <= 0 {
                continue;
            }
            let cell = e.cell(s);
            let n = s.enemies[e.spawn.enemy].block;
            if cell == HIDDEN {
                continue;
            }
            if let Some((j, u)) = self.units.iter_mut().enumerate().find(|(_, u)| {
                u.hp > 0
                    && u.pick.cell == cell
                    && s.ops[u.pick.op].block >= s.enemies[e.spawn.enemy].required_block
                    && s.ops[u.pick.op].block.saturating_sub(u.used) >= n
            }) {
                u.used += n;
                e.blocked = Some(j);
            }
        }
    }
    fn stamp(&mut self, s: &Stage) {
        let mut h = self.trace;
        let mut push = |value: u64| h = (h ^ value).wrapping_mul(0x100_0000_01b3);
        push(self.tick as u64);
        push(self.dp as u64);
        push(self.lives as u64);
        push(self.activations.len() as u64);
        push(self.kills as u64);
        push(self.leaked as u64);
        push(self.wave as u64);
        for u in &self.units {
            push(((u.pick.op as u64) << 48) | ((u.pick.cell as u64) << 32) | u.hp as u64);
        }
        for e in &self.active {
            push(((e.spawn.ordinal as u64) << 48) | ((e.cell(s) as u64) << 32) | e.hp as u64);
        }
        self.trace = h;
    }
    fn run(
        &mut self,
        s: &Stage,
        commands: Commands<'_>,
        until: Option<u32>,
        b: &Budget,
    ) -> Result<Option<Outcome>> {
        let mut i = 0;
        let mut j = 0;
        let remaining =
            |i: usize, j: usize| matches!(&commands,Commands::Fixed(a,k) if i<a.len()||j<k.len());
        loop {
            if b.should_stop() {
                bail!("interrupted")
            }
            let mut t = if self.events == 0 {
                0
            } else {
                self.next_time(s)
            };
            // A passive read between events advances the continuous clock
            // (income, blocked movement, regeneration) but is not an extra
            // combat turn. No ad-hoc attacks/heals, event count or trace.
            if let Some(end) = until
                && end < t
                && !remaining(i, j)
            {
                self.advance(s, end, b)?;
                return Ok(None);
            }
            if let Some(end) = until {
                t = t.min(end)
            }
            let command = match commands {
                Commands::Draft(picks) => picks.get(i).map(|&p| (p, self.affordable(s, p))),
                Commands::Fixed(actions, skills) => {
                    if let Some(a) = skills.get(j) {
                        ensure!(
                            a.tick > self.tick && a.tick <= MAX_TIME,
                            "non_monotonic_skill"
                        );
                        t = t.min(a.tick)
                    }
                    if let Some(a) = actions.get(i) {
                        ensure!(
                            a.tick > self.tick && a.tick <= MAX_TIME,
                            "non_monotonic_action"
                        );
                        if a.tick <= t {
                            Some((Pick::decode(a, s)?, a.tick))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
            };
            if let Some((_, at)) = command {
                t = t.min(at)
            }
            self.advance(s, t, b)?;
            let deploying = command.is_some_and(|c| c.1 == t);
            if let Some((p, at)) = command
                && at == t
            {
                self.deploy(s, p)?;
                i += 1;
            }
            self.block(s);
            match commands {
                Commands::Draft(_) if !deploying => self.activate(s)?,
                Commands::Fixed(_, skills) => {
                    if let Some(a) = skills.get(j)
                        && a.tick == t
                    {
                        ensure!(!deploying, "conflicting_actions");
                        let k = self
                            .units
                            .iter()
                            .position(|u| s.ops[u.pick.op].member.id == a.operator)
                            .context("skill_operator_not_deployed")?;
                        self.use_skill(s, k)?;
                        j += 1;
                    }
                }
                _ => {}
            }
            self.attack(s, b)?;
            self.retaliation(s, b)?;
            self.events += 1;
            self.stamp(s);
            if let Some(end) = self.ended(s) {
                ensure!(!remaining(i, j), "unplayed_action");
                return Ok(Some(self.outcome(s, end)));
            }
            if until == Some(t) {
                ensure!(!remaining(i, j), "committed_action_after_observation");
                return Ok(None);
            }
            if self.events >= MAX_EVENTS {
                ensure!(!remaining(i, j), "event_limit");
                return Ok(Some(self.outcome(s, End::Stalled)));
            }
        }
    }
}
