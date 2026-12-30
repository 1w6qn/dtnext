//! Offline, deterministic frame simulation and tactical search.
#![forbid(unsafe_code)]
pub mod bench;
mod compaction;
pub mod context;
pub mod coverage;
pub mod distill;
pub mod evidence;
pub use sim::frames;
mod map;
mod rng;
mod roster;
mod rules;
mod search;
pub mod seeds;
mod sim;
mod source;
mod stage;
pub mod variants;
mod view;

pub use crate::{
    compaction::{margin::inspect as margin, shorten::compact},
    context::{RacingEnemyData, RacingInput},
    map::Facing,
    roster::{FPS, Operator, OperatorPool},
    search::{Engine, Job, Options, Prepared, RollingInput},
    sim::{Activation, Correction, Deploy, End, Hp, Observation, Outcome, Plan, World},
    source::{
        Catalog, Entry, FinishClock, Identity, MODEL, MotionSource, Settings, SpawnClock, read_file,
    },
    stage::{Stage, racing::Report as RacingReport},
    view::sheet,
};
pub use dtnext_plan_stream as flow;
pub const DISCLAIMER: &str =
    "本地逐帧试算。战果、机制证据和同局客户端对照分别报告，未对齐的机制不计入正式验收。";

use anyhow::Result;
use flow::{Budget, Report, Stream, Verified};
use std::sync::Arc;

impl Catalog {
    pub fn roster(&self) -> &OperatorPool {
        &self.roster
    }
    pub fn package_hash(&self) -> &str {
        &self.pkg.content_hash
    }
    pub fn inspect_racing(&self, entry: &Entry) -> Result<Option<RacingReport>> {
        let (row, buf, _) = self.root(entry)?;
        stage::racing::inspect(self, entry, row, buf, self.context.racing.as_ref())
    }
    /// Eager preprocessing for repeated snapshots of the same map.
    pub fn prepare(
        &self,
        entry: &Entry,
        variant: Option<u64>,
        b: &Budget,
    ) -> Result<Arc<Prepared>> {
        let stage = Stage::load_variant(self, entry, b, variant)?;
        Ok(Arc::new(Prepared::new(stage, b)?))
    }
    fn plan_stage(&self, plan: &Plan, b: &Budget) -> Result<Stage> {
        let entry = self.stage(&plan.identity.stage)?;
        anyhow::ensure!(
            self.battle_seed.is_none() || self.battle_seed == plan.identity.battle_seed,
            "plan_battle_seed_mismatch"
        );
        anyhow::ensure!(
            self.context.is_empty() || self.context.resolved(&self.pkg)? == plan.identity.context,
            "plan_context_mismatch"
        );
        Stage::load_battle(
            self,
            entry,
            b,
            plan.identity.variant,
            plan.identity.battle_seed,
            &plan.identity.context,
        )
    }
    /// Replay on the original stage variant and compare the complete outcome.
    pub fn verify(&self, plan: &Plan, b: &Budget) -> Result<Stage> {
        let stage = self.plan_stage(plan, b)?;
        plan.check(&stage, b)?;
        Ok(stage)
    }
}
impl Default for Options {
    fn default() -> Self {
        Self {
            attempts: 128,
            seed: 0,
        }
    }
}

impl Prepared {
    /// Static or timed planning. The callback observes strict improvements
    /// only and runs inline, so it must not block under a short budget.
    pub fn plan(
        self: &Arc<Self>,
        obs: Observation,
        options: Options,
        b: &Budget,
        publish: impl FnMut(&Verified<Plan, i64>),
    ) -> Result<Report<Plan, i64>> {
        let mut engine = Engine::build(Job::new(self.clone(), obs, options, b)?, None, 0);
        Ok(flow::run(&mut engine, b, publish))
    }
}
/// Validate and submit each job with the same budget. Drop requests cancellation.
/// Call `Stream::shutdown` to wait for the worker.
pub fn rolling() -> std::io::Result<Stream<Job, Plan, i64>> {
    Stream::spawn_with_hint(|job: Job, b: &Budget, old: Option<&Verified<Plan, i64>>| {
        Engine::build(job, old.map(|x| &x.plan), b.revision())
    })
}

pub mod cli;
