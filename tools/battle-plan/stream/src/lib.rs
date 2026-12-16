//! Budgeted incremental planning. `Search` owns domain logic and replay;
//! this crate owns deadlines, monotonic quality, cancellation, and publication.
//! A replay result is only a claim about the model supplied by the caller.
#![forbid(unsafe_code)]

mod budget;
mod service;
mod stream;

pub use budget::Budget;
pub use service::{Command, ErrorKind, Event, MAX_INPUT_BYTES, serve};
pub use stream::{Cursor, Snapshot, Stream, SubmitError};

use std::borrow::Borrow;
use std::time::{Duration, Instant};

/// Advance one bounded quantum. Long inner loops must poll `Budget::should_stop`.
/// `verify` must replay against the same input state as `step`, independently
/// of any optimistic scores used for ranking search nodes.
pub trait Search {
    type Plan;
    type Score: Ord;

    fn step(&mut self, budget: &Budget) -> Step<Self::Plan>;
    fn verify(&self, plan: &Self::Plan, budget: &Budget) -> Verdict<Self::Score>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step<P> {
    Pending,
    Candidate(P),
    /// No further suggestions. Heuristic exhaustion is not a proof.
    Exhausted,
    /// The domain search has actually proved there is no complete solution.
    Infeasible,
}

/// Scores are maximized *within* a quality tier. Partial plans are never wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict<S> {
    Reject,
    Partial(S),
    Complete(S),
    Perfect(S),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    Partial,
    Complete,
    Perfect,
}

impl Quality {
    pub fn is_complete(self) -> bool {
        matches!(self, Self::Complete | Self::Perfect)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Perfect,
    Exhausted,
    Infeasible,
    /// Computation cutoff, which may be earlier than the hard output deadline.
    Deadline,
    Cancelled,
    Superseded,
}

#[derive(Clone, Debug)]
pub struct Verified<P, S> {
    pub revision: u64,
    pub quality: Quality,
    pub score: S,
    pub plan: P,
    /// Time from budget creation, not from the start of the worker.
    pub elapsed: Duration,
}

pub type Report<P, S> = Outcome<Verified<P, S>>;

#[derive(Clone, Debug)]
pub struct Outcome<V> {
    pub revision: u64,
    pub stop: Stop,
    pub best: Option<V>,
    pub steps: u64,
    pub candidates: u64,
    pub rejected: u64,
    pub improvements: u64,
    pub first_verified: Option<Duration>,
    pub first_complete: Option<Duration>,
    pub elapsed: Duration,
    /// Time actually beyond the *hard* deadline, not the reserved cutoff.
    pub overrun: Duration,
}

/// Run synchronously until the first perfect result, exhaustion or interruption.
/// `emit` sees *only* strictly better replayed results. Keep it bounded; no
/// arbitrary user code can be forcibly preempted on the calling thread.
/// Use `Stream` to decouple a slow reader from the search.
pub fn run<D: Search + ?Sized>(
    engine: &mut D,
    budget: &Budget,
    mut emit: impl FnMut(&Verified<D::Plan, D::Score>),
) -> Report<D::Plan, D::Score> {
    drive(engine, budget, |v| {
        emit(&v);
        v
    })
}

// Synchronous use moves the result directly. Streaming stores it in an Arc
// without cloning a candidate, even with many independent readers.
fn drive<D: Search + ?Sized, V: Borrow<Verified<D::Plan, D::Score>>>(
    engine: &mut D,
    budget: &Budget,
    mut publish: impl FnMut(Verified<D::Plan, D::Score>) -> V,
) -> Outcome<V> {
    let mut best: Option<V> = None;
    let (mut steps, mut candidates, mut rejected, mut improvements) = (0, 0, 0, 0);
    let (mut first_verified, mut first_complete) = (None, None);
    let stop = loop {
        if let Some(reason) = budget.stop_reason() {
            break reason;
        }
        steps += 1;
        let outcome = engine.step(budget);
        if !matches!(outcome, Step::Pending) {
            if let Some(reason) = budget.stop_reason() {
                break reason;
            }
        }
        let plan = match outcome {
            Step::Pending => continue,
            Step::Exhausted => break Stop::Exhausted,
            Step::Infeasible => {
                // A replayed complete plan disproves this particular claim.
                if first_complete.is_some() {
                    break Stop::Exhausted;
                }
                break Stop::Infeasible;
            }
            Step::Candidate(plan) => plan,
        };

        candidates += 1;
        let (quality, score) = match engine.verify(&plan, budget) {
            Verdict::Reject => {
                rejected += 1;
                continue;
            }
            Verdict::Partial(score) => (Quality::Partial, score),
            Verdict::Complete(score) => (Quality::Complete, score),
            Verdict::Perfect(score) => (Quality::Perfect, score),
        };
        if let Some(incumbent) = &best {
            let old = incumbent.borrow();
            if (quality, &score) <= (old.quality, &old.score) {
                continue;
            }
        }
        // Re-check after replay and scoring: neither can smuggle a late result
        // into the stream even if an implementation ignored its own deadline.
        let elapsed = match budget.checkpoint() {
            Ok(elapsed) => elapsed,
            Err(reason) => break reason,
        };
        first_verified.get_or_insert(elapsed);
        if quality.is_complete() {
            first_complete.get_or_insert(elapsed);
        }
        improvements += 1;
        best = Some(publish(Verified {
            revision: budget.revision(),
            quality,
            score,
            plan,
            elapsed,
        }));
        if quality == Quality::Perfect {
            break Stop::Perfect;
        }
    };
    let stop = budget.interruption().unwrap_or(stop);
    if matches!(stop, Stop::Cancelled | Stop::Superseded) {
        best = None;
    }
    let (elapsed, overrun) = budget.timing(Instant::now());
    Outcome {
        revision: budget.revision(),
        best,
        stop,
        steps,
        candidates,
        rejected,
        improvements,
        first_verified,
        first_complete,
        elapsed,
        overrun,
    }
}
