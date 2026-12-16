//! Standalone offline DTNext planner. Build one immutable catalog per
//! release/roster, then share a prepared stage across observations.
//! A solution is evidence for this approximation only, never native proof.
#![forbid(unsafe_code)]
mod map;
mod margin;
mod roster;
mod rules;
mod search;
mod shorten;
mod sim;
mod source;
mod stage;
pub mod variants;
mod view;

pub use crate::{
    map::Facing,
    margin::inspect as margin,
    roster::{FPS, Operator, OperatorPool},
    search::{Engine, Job, Options, Prepared, RollingInput},
    shorten::compact,
    sim::{Activation, Correction, Deploy, End, Observation, Outcome, Plan, World},
    source::{Catalog, Entry, Identity, MODEL, Settings, read_file},
    stage::Stage,
    view::sheet,
};
pub use dtnext_plan_stream as flow;
pub const DISCLAIMER: &str = "仅经本地格点模型复验，不等同真实客户端通关。";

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
    /// Eager preprocessing for repeated snapshots of the same map.
    pub fn prepare(&self, key: &str, b: &Budget) -> Result<Arc<Prepared>> {
        self.prepare_variant(key, None, b)
    }
    pub fn prepare_variant(
        &self,
        key: &str,
        variant: Option<u64>,
        b: &Budget,
    ) -> Result<Arc<Prepared>> {
        let stage = Stage::load_variant(self, self.stage(key)?, b, variant)?;
        Ok(Arc::new(Prepared::new(stage, b)?))
    }
    /// Reopen the exact stage, check all identities, execute every command,
    /// and compare the measured outcome with the original report.
    pub fn verify(&self, plan: &Plan, b: &Budget) -> Result<Stage> {
        let stage = Stage::load_variant(
            self,
            self.stage(&plan.identity.stage)?,
            b,
            plan.identity.variant,
        )?;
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
/// Revision-isolated rolling search. Validate input via Job::new with the same
/// budget that you submit. Drop cancels outstanding work and joins the worker.
pub fn rolling() -> std::io::Result<Stream<Job, Plan, i64>> {
    Stream::spawn_with_hint(|job: Job, b: &Budget, old: Option<&Verified<Plan, i64>>| {
        Engine::build(job, old.map(|x| &x.plan), b.revision())
    })
}

pub mod cli;
