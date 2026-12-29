//! Deterministic, discrete-event model. The optimizer proposes an order only;
//! this simulator schedules legal timestamps, then a fresh strict replay checks
//! the published timestamps without searching, rescheduling or dropping an action.

mod deployment;
mod observation;
mod plan;
mod timeline;

pub(crate) use plan::committed_counts;

use crate::{
    map::{Facing, HIDDEN, Mask},
    roster::{Effect, FPS, Skill},
    source::Identity,
    stage::{MAX_TIME, Spawn, Stage, Timing, move_frames},
};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::resources::sha256;
use dtnext_plan_stream::{Budget, Quality};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
                .operator_index(&a.operator)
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

impl End {
    pub(crate) fn quality(self) -> Quality {
        match self {
            Self::Perfect => Quality::Perfect,
            Self::Cleared => Quality::Complete,
            Self::Defeat | Self::Timeout | Self::Stalled => Quality::Partial,
        }
    }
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
    pub(crate) fn rank(&self) -> (Quality, i64) {
        (self.end.quality(), self.score())
    }

    pub fn score(&self) -> i64 {
        let survival = i64::from(self.lives.max(0));
        // Scores are comparable only within one verdict class.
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
}
