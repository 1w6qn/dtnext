mod draft;
mod engine;
mod jobs;
mod pressure;
mod repair;

use draft::Focus;
pub use jobs::{Job, Options, RollingInput};
use pressure::{LANES, Lane, Pressure};

use crate::{
    map::{Facing, HIDDEN, Mask},
    roster::{Effect, FPS, Operator},
    sim::{
        ACTION_CAP, End, Observation, Outcome, Pick, Plan, Tactics, World, committed_counts, damage,
    },
    stage::{Spawn, Stage},
};
use anyhow::{Result, bail, ensure};
use dtnext_plan_stream::{Budget, Quality, Search, Step, Verdict};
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

pub struct Prepared {
    pub stage: Stage,
    rows: Vec<OptionRow>,
    escort: Mask,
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
                op.effect.support(),
                op.traits.near_damage.is_some()
                    || matches!(
                        op.skill,
                        Some(
                            crate::roster::Skill::Toggle { .. }
                                | crate::roster::Skill::Window { range: Some(_), .. }
                        )
                    ),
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
                if !op.effect.support() {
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
            escort: p.escort,
            air: p.air_ratio,
            threat: p.damage,
            lanes: p.lanes,
        })
    }
    pub fn placements(&self) -> usize {
        self.rows.len()
    }
}

use crate::rng::Rng;

const ATTEMPTS_PER_EPOCH: u32 = 512;
const SEEN_ORDER_LIMIT: usize = 8192;

// Rotate search objectives without changing the public ranking.
fn local_objective(
    out: &Outcome,
    epoch: u32,
    (quality, score): (Quality, i64),
) -> (Quality, i64, i64, i64) {
    let first = out.first_leak.map_or(out.tick, |hit| hit.tick);
    let spare = out.first_leak.map_or(0, |hit| hit.hp.raw());
    match epoch % 4 {
        0 => (quality, score, 0, 0),
        1 => (quality, i64::from(first / FPS), -spare, score),
        2 => (quality, out.kills as i64, -spare, score),
        _ => (quality, i64::from(out.lives), i64::from(first), score),
    }
}
pub struct Engine {
    job: Job,
    rng: Rng,
    root_seed: u64,
    attempt: u32,
    seen: HashSet<(Vec<Pick>, Tactics)>,
    advice: repair::Advice,
    epoch_best: Option<(Quality, i64, i64, i64)>,
    hint: Vec<Pick>,
    elite: Vec<Pick>,
    focus: Option<Focus>,
    verified_best: std::cell::Cell<Option<(Quality, i64)>>,
    prior_candidate: Option<Plan>,
    pub last_error: Option<String>,
    effective: usize,
}
