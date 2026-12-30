//! 每次推进一个逻辑帧。搜索只选择操作，固定回放使用同一套结算顺序。

macro_rules! record {
    ($log:expr, $($fields:tt)*) => {
        if let Some(log) = &mut $log {
            log.push(serde_json::json!({$($fields)*}));
        }
    };
}

mod aftershock;
mod arts;
mod aura;
mod danger;
mod debuffs;
mod deployment;
mod detour;
mod doll;
mod drama;
mod effects;
mod element;
mod enemy;
mod engagement;
mod evade;
mod explosions;
pub mod frames;
mod health;
mod tersia;
pub use health::Hp;
pub(crate) use health::damage;
mod hostile;
mod hunter;
mod medic;
mod motion;
mod observation;
mod obstacles;
mod originium;
mod passives;
mod plan;
mod playback;
mod pollution;
mod projectile;
mod reinforcement;
mod skills;
mod storage;
mod summons;
mod talents;
mod terrain;
mod timeline;

pub(crate) use plan::committed_counts;
pub(crate) use timeline::unopposed_exit;

use crate::{
    map::{Facing, HIDDEN, Mask, Point},
    roster::{Effect, FPS, Skill},
    source::Identity,
    stage::{MAX_TIME, Spawn, Stage, Timing, TrackEnd},
};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::resources::sha256;
use dtnext_plan_stream::{Budget, Quality};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod bard;
mod combat;

const NEVER: u32 = u32::MAX;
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
    AwaitingInput,
}

impl End {
    pub(crate) fn terminal(self) -> bool {
        matches!(self, Self::Defeat | Self::Cleared | Self::Perfect)
    }
    pub(crate) fn quality(self) -> Quality {
        match self {
            Self::Perfect => Quality::Perfect,
            Self::Cleared => Quality::Complete,
            Self::Defeat | Self::Timeout | Self::Stalled | Self::AwaitingInput => Quality::Partial,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Incident {
    pub tick: u32,
    pub index: usize,
    pub hp: Hp,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub end: End,
    pub tick: u32,
    pub expected: usize,
    pub required_total: usize,
    pub resolved_required: usize,
    pub unharmful_exits: usize,
    pub civilian_casualties: usize,
    pub civilian_life_lost: i32,
    pub spawned: usize,
    pub kills: usize,
    pub required_kills: usize,
    pub last_required_kill: Option<u32>,
    pub leaked: usize,
    pub lives: i32,
    pub deaths: usize,
    pub dp: i32,
    pub first_leak: Option<Incident>,
    pub first_death: Option<Incident>,
    pub events: u32,
    pub random_draws: u32,
    pub map_draws: u32,
    pub trace: String,
    pub mechanisms: Vec<String>,
}
impl Outcome {
    pub(crate) fn rank(&self) -> (Quality, i64) {
        (self.end.quality(), self.score())
    }

    pub fn score(&self) -> i64 {
        // 有计算缺口的战果共用 Partial 等级，仍应优先选择本地通关的方案。
        let result = match self.end {
            End::Perfect => 2,
            End::Cleared => 1,
            _ => 0,
        };
        let progress = self.required_kills + self.unharmful_exits;
        let urgent = self.first_leak.map_or_else(
            || match self.end {
                End::Timeout | End::Stalled | End::AwaitingInput => 0,
                _ => self.tick,
            },
            |i| i.tick,
        );
        result * 100_000_000_000_000
            + progress as i64 * 1_000_000_000
            + self.spawned as i64 * 1_000_000
            + i64::from(self.lives.clamp(0, 1_000_000)) * 10_000_000
            - self.deaths as i64 * 100_000
            + i64::from(urgent)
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
    pub assessment: frames::Assessment,
    pub fingerprint: String,
}

#[derive(Clone)]
pub struct Unit {
    pub pick: Pick,
    pub mask: Mask,
    near: Option<(Mask, f32)>,
    pub hp: Hp,
    max_hp: i32,
    attack_bonus: f32,
    melee_bonus: (f32, f32),
    song: bard::Song,
    buff_targets: Vec<usize>,
    slows: Vec<(u32, f32)>,
    armor_loss: debuffs::ArmorLoss,
    afflictions: reinforcement::Afflictions,
    frost_speed_ratio: f32,
    chill: explosions::Chill,
    infection: Option<terrain::Exposure>,
    used: u8,
    storage: storage::Storage,
    windup: Option<Box<combat::Windup>>,
    continuing_attack: bool,
    ready: u32,
    next_search: u32,
    income: u32,
    pub deployed: u32,
    pub preplaced: bool,
    doll: Option<doll::State>,
    contamination: pollution::Exposure,
    paid: i32,
    removed: Option<u32>,
    block: u8,
    toggle: bool,
    regeneration: health::Recovery,
    skill_ready: u32,
    until: u32,
    ammo: Option<u32>,
    magazine: Option<hunter::Magazine>,
    last_stand_until: Option<u32>,
    healing: Vec<passives::Healing>,
    sp: u32,
    drone_target: Option<usize>,
    drone_stacks: u8,
}
#[derive(Clone)]
struct Target {
    preceding_units: usize,
    pending_born: Option<u32>,
    stats: danger::Stats,
    regeneration: health::Recovery,
    spawn: Spawn,
    wave: usize,
    base: u32,
    node: usize,
    hp: Hp,
    ready: u32,
    next_search: u32,
    windup: Option<Box<hostile::Windup>>,
    movement: u32,
    position: Point,
    velocity: Point,
    wind: Vec<terrain::Wind>,
    blocked_at: u32,
    blocked: Option<usize>,
    obstacle: Option<u16>,
    detour: Option<std::sync::Arc<crate::stage::Track>>,
    drama: Option<Box<drama::State>>,
    evade: Option<Box<evade::State>>,
    tersia: Option<Box<tersia::State>>,
    medic: Option<Box<medic::State>>,
    originium: Option<Box<originium::State>>,
    stopped_by: Option<u16>,
    weakened_until: u32,
    attack_delta: f32,
    stunned_until: u32,
    bound_until: u32,
    marked_by: Option<usize>,
    slow_until: u32,
    doll_slow: f32,
    executed_by: Option<usize>,
    weaknesses: Vec<talents::Weakness>,
    arts_debuff: Option<arts::Debuff>,
    necrosis: element::Necrosis,
    abilities: enemy::State,
    engagement: Option<Box<engagement::Engagement>>,
    summons: Option<Box<reinforcement::State>>,
    escort: reinforcement::Escort,
    infection: Option<terrain::Exposure>,
    contact: Option<u16>,
}
impl Target {
    fn next(&self, s: &Stage, t: u32) -> u32 {
        let Some(p) = self.track(s).nodes.get(self.node + 1) else {
            return t;
        };
        match p.after {
            Timing::Travel(_) => t.saturating_add(1),
            Timing::Wait(n) => t.saturating_add(n),
            Timing::Play(n) => t.max(n),
            Timing::Wave(n) => t.max(self.base.saturating_add(n)),
            Timing::Fragment(n) => t.max(
                self.base
                    .saturating_add(self.spawn.fragment)
                    .saturating_add(n),
            ),
            Timing::Jump => t,
            Timing::Unreachable => NEVER,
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
    pub dp_cap: i32,
    pub lives: i32,
    pub units: Vec<Unit>,
    summons: Vec<summons::Summon>,
    pub activations: Vec<Activation>,
    pub disabled: Vec<bool>,
    locked_cards: std::collections::BTreeSet<usize>,
    pub blocked: Mask,
    active: Vec<Target>,
    reinforcements: reinforcement::Reinforcements,
    wave: usize,
    base: u32,
    cursor: usize,
    cue_cursor: usize,
    fragment_delay: u32,
    missing_base: bool,
    events: u32,
    triggered: frames::Triggered,
    journal: Option<Vec<serde_json::Value>>,
    rng: effects::Chance,
    used_devices: Mask,
    sealed: Mask,
    vents: Vec<(u16, u32)>,
    explosions: Vec<explosions::Explosion>,
    projectiles: Vec<combat::Flight>,
    hostile_shots: Vec<hostile::Shot>,
    has_civilians: bool,
    has_dolls: bool,
    has_frost: bool,
    danger: Option<danger::DangerClock>,
    pub(crate) barriers: BTreeMap<u16, Hp>,
    obstacles: obstacles::Obstacles,
    pollution: pollution::Field,
    detours: Vec<Option<std::sync::Arc<crate::stage::Track>>>,
    civilian_casualties: usize,
    civilian_life_lost: i32,
    resolved_required: usize,
    unharmful_exits: usize,
    kills: usize,
    required_kills: usize,
    last_required_kill: Option<u32>,
    tersia_win_at: Option<u32>,
    spawned: usize,
    leaked: usize,
    deaths: usize,
    withdrawn: usize,
    first_leak: Option<Incident>,
    /// Actual resources at the first leak, before commands on that frame.
    pub(crate) leak_resources: Option<(i32, usize, u16)>,
    pub(crate) review: Option<Box<Review>>,
    first_death: Option<Incident>,
    trace: u64,
}

#[derive(Debug, Serialize)]
pub struct View {
    tick: u32,
    dp_cap: i32,
    obstacles: serde_json::Value,
    awaiting_input: bool,
    pollution: Option<serde_json::Value>,
    dp: i32,
    lives: i32,
    spawned: usize,
    kills: usize,
    required_kills: usize,
    civilian_casualties: usize,
    civilian_life_lost: i32,
    leaked: usize,
    units: Vec<(Deploy, Hp)>,
    enemies: Vec<ViewTarget>,
    barriers: BTreeMap<u16, Hp>,
}
#[derive(Debug, Serialize)]
struct ViewTarget {
    ordinal: usize,
    id: String,
    hp: Hp,
    position: Option<(i16, i16)>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct Tactics {
    pub deploy_gap: u32,
    pub skill_delay: u32,
    pub extra_targets: u8,
    pub stop_when_idle: bool,
}

#[derive(Clone, Copy)]
enum Commands<'a> {
    Draft(&'a [Pick], Tactics),
    Fixed(&'a [Deploy], &'a [Activation]),
    Ordered(&'a [frames::Order]),
}

impl World {
    pub fn slots(&self, s: &Stage) -> usize {
        s.rules.limit.saturating_sub(
            self.units
                .iter()
                .filter(|u| u.hp > 0 && !u.preplaced && !s.ops[u.pick.op].traits.free_slot)
                .count(),
        )
    }

    pub fn view(&self, s: &Stage) -> View {
        View {
            tick: self.tick,
            dp_cap: self.dp_cap,
            obstacles: self.obstacles.view(s),
            awaiting_input: self.ended(s) == Some(End::AwaitingInput),
            pollution: self.pollution.enabled().then(|| self.pollution.view(s)),
            dp: self.dp,
            lives: self.lives,
            spawned: self.spawned,
            kills: self.kills,
            required_kills: self.required_kills,
            civilian_casualties: self.civilian_casualties,
            civilian_life_lost: self.civilian_life_lost,
            leaked: self.leaked,
            units: self
                .units
                .iter()
                .map(|u| (u.pick.encode(u.deployed, s), u.hp))
                .collect(),
            barriers: self.barriers.clone(),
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
        self.try_tactics(s, picks, Tactics::default(), b)
    }
    pub(crate) fn try_tactics(
        &mut self,
        s: &Stage,
        picks: &[Pick],
        tactics: Tactics,
        b: &Budget,
    ) -> Result<Outcome> {
        self.run(s, Commands::Draft(picks, tactics), None, b)?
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
                && actions.len() + self.units.iter().filter(|u| !u.preplaced).count()
                    <= s.rules.squad.min(ACTION_CAP),
            "squad_overflow"
        );
        self.run(s, Commands::Fixed(actions, skills), None, b)?
            .context("missing_result")
    }

    fn victory_due(&self, s: &Stage) -> Option<u32> {
        if self.tersia_win_at.is_some() {
            return self.tersia_win_at;
        }
        if s.sandbox.is_some() || s.identity.finish_clock == crate::FinishClock::Immediate {
            return None;
        }
        if self.resolved_required != self.required_total(s) {
            return None;
        }
        self.last_required_kill
            .map(|tick| tick.saturating_add(FPS - 1))
    }

    fn ended(&self, s: &Stage) -> Option<End> {
        if self.missing_base {
            return Some(End::AwaitingInput);
        }
        if self.lives <= 0 {
            return Some(if s.sandbox.is_some() {
                End::AwaitingInput
            } else {
                End::Defeat
            });
        }
        if self.tersia_win()
            || (self.wave == s.waves.len()
                && self.resolved_required == self.required_total(s)
                && self.tick >= self.base
                && self.victory_due(s).is_none_or(|due| self.tick >= due)
                && !self.tersia_pending(s))
        {
            if s.sandbox.is_some() {
                return Some(End::AwaitingInput);
            }
            return Some(if self.leaked == 0 && self.civilian_life_lost == 0 {
                End::Perfect
            } else {
                End::Cleared
            });
        }
        if self.tick >= s.rules.timeout.min(MAX_TIME) {
            return Some(if s.sandbox.is_some() {
                End::AwaitingInput
            } else {
                End::Timeout
            });
        }
        None
    }

    fn outcome(&self, s: &Stage, end: End) -> Outcome {
        Outcome {
            end,
            tick: self.tick,
            expected: s.expected + self.reinforcements.created,
            required_total: self.required_total(s),
            resolved_required: self.resolved_required,
            unharmful_exits: self.unharmful_exits,
            spawned: self.spawned,
            kills: self.kills,
            required_kills: self.required_kills,
            last_required_kill: self.last_required_kill,
            civilian_casualties: self.civilian_casualties,
            civilian_life_lost: self.civilian_life_lost,
            leaked: self.leaked,
            lives: self.lives,
            deaths: self.deaths,
            dp: self.dp,
            first_leak: self.first_leak,
            first_death: self.first_death,
            events: self.events,
            random_draws: self.rng.count,
            map_draws: self.rng.map_count,
            trace: format!("{:016x}", self.trace),
            mechanisms: self.triggered.names(s),
        }
    }
}
