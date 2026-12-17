//! A cooperative stop finishes the current candidate and keeps previously
//! verified work. A hard cancellation still discards the interrupted result.
use crate::{
    Engine, Observation, Plan,
    flow::{Budget, Report, Search, Step, Verdict, run},
};
use std::{
    cell::Cell,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Input {
    pub observation: Observation,
    pub prior: Option<Plan>,
    pub first_clear: bool,
    pub pause: Option<PathBuf>,
}

struct Session<'a> {
    search: &'a mut Engine,
    first_clear: bool,
    pause: Option<PathBuf>,
    checked: Option<Instant>,
    complete: Cell<bool>,
    reason: Option<&'static str>,
}

impl Search for Session<'_> {
    type Plan = Plan;
    type Score = i64;
    fn step(&mut self, b: &Budget) -> Step<Plan> {
        if self.complete.get() {
            self.reason = Some("first_clear");
            return Step::Exhausted;
        }
        if let Some(path) = &self.pause
            && self
                .checked
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(30))
        {
            self.checked = Some(Instant::now());
            if path.is_file() {
                self.reason = Some("paused");
                return Step::Exhausted;
            }
        }
        self.search.step(b)
    }
    fn verify(&self, plan: &Plan, b: &Budget) -> Verdict<i64> {
        let verdict = self.search.verify(plan, b);
        if self.first_clear && matches!(&verdict, Verdict::Complete(_)) {
            self.complete.set(true);
        }
        verdict
    }
}

pub(super) fn search(
    engine: &mut Engine,
    b: &Budget,
    first_clear: bool,
    pause: Option<PathBuf>,
) -> (Report<Plan, i64>, Option<&'static str>) {
    if !first_clear && pause.is_none() {
        return (run(engine, b, |_| {}), None);
    }
    let mut session = Session {
        search: engine,
        first_clear,
        pause,
        checked: None,
        complete: Cell::new(false),
        reason: None,
    };
    let result = run(&mut session, b, |_| {});
    (result, session.reason)
}
