//! Replay guarantees apply only to the caller's search model.
#![forbid(unsafe_code)]

mod budget {
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    use std::sync::{Arc, Mutex, Weak};
    use std::time::{Duration, Instant};

    use crate::Stop;

    const ACTIVE: u8 = 0;
    const CANCELLED: u8 = 1;
    const SUPERSEDED: u8 = 2;

    /// A cancellation handle may outlive a session. Weak subscriptions wake
    /// sleeping readers without keeping a stream or any of its inputs alive.
    pub(crate) trait Wake: Send + Sync {
        fn wake(&self);
    }

    #[derive(Debug, Default)]
    struct Cancellation {
        flag: AtomicBool,
        waiters: Mutex<Vec<Weak<dyn Wake>>>,
    }

    // Separate each submission from its caller's cancellation group. A delayed
    // cancel from an older revision must never kill the next search.
    #[derive(Debug)]
    struct Lease {
        revision: u64,
        state: AtomicU8,
    }

    /// Monotonic, absolute budget. Time spent in a queue, building the search,
    /// simulating and validating a candidate all comes from the same clock.
    /// Clones share cancellation; services can keep a clone as a cancellation token.
    #[derive(Clone, Debug)]
    pub struct Budget {
        started: Instant,
        deadline: Option<Instant>,
        cutoff: Option<Instant>,
        cancelled: Arc<Cancellation>,
        lease: Option<Arc<Lease>>,
    }

    impl Budget {
        /// Absolute deadline, including a past deadline (no search will run).
        pub fn until(deadline: Instant) -> Self {
            Self::from_times(Instant::now(), Some(deadline))
        }

        /// Out-of-range durations fail closed. For no time limit use `unlimited`.
        pub fn for_duration(duration: Duration) -> Self {
            let started = Instant::now();
            Self::from_times(
                started,
                Some(started.checked_add(duration).unwrap_or(started)),
            )
        }

        /// Start the clock at request arrival, so decoding and reconstruction
        /// count in both deadline checks and elapsed-time measurements.
        /// Invalid durations and start times in the future fail closed.
        pub fn since(started: Instant, duration: Duration) -> Self {
            let now = Instant::now();
            if started > now {
                return Self::from_times(now, Some(now));
            }
            Self::from_times(
                started,
                Some(started.checked_add(duration).unwrap_or(started)),
            )
        }

        pub fn unlimited() -> Self {
            Self::from_times(Instant::now(), None)
        }

        fn from_times(started: Instant, deadline: Option<Instant>) -> Self {
            Self {
                started,
                deadline,
                cutoff: deadline,
                cancelled: Arc::default(),
                lease: None,
            }
        }

        /// Reserve time for returning to the caller or serializing a result.
        /// Never extends an existing cutoff. No effect on unlimited budgets.
        pub fn with_reserve(mut self, reserve: Duration) -> Self {
            if let (Some(deadline), Some(previous)) = (self.deadline, self.cutoff) {
                self.cutoff =
                    Some(previous.min(deadline.checked_sub(reserve).unwrap_or(self.started)));
            }
            self
        }

        pub fn deadline(&self) -> Option<Instant> {
            self.deadline
        }

        pub fn cutoff(&self) -> Option<Instant> {
            self.cutoff
        }

        /// Remaining computation time, after any output reserve.
        pub fn remaining(&self) -> Option<Duration> {
            self.cutoff
                .map(|end| end.saturating_duration_since(Instant::now()))
        }

        pub fn elapsed(&self) -> Duration {
            self.started.elapsed()
        }

        pub fn revision(&self) -> u64 {
            self.lease.as_ref().map_or(0, |lease| lease.revision)
        }

        /// Explicit cancellation applies to every clone of this token. To
        /// cancel one submission even if a caller reuses its token use `Stream::cancel`.
        pub fn cancel(&self) {
            if self.cancelled.flag.swap(true, Ordering::AcqRel) {
                return;
            }
            // Never hold the subscription lock while entering a mailbox.
            let waiters = {
                let mut waiters = self
                    .cancelled
                    .waiters
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                std::mem::take(&mut *waiters)
            };
            for waiter in waiters {
                if let Some(observer) = waiter.upgrade() {
                    observer.wake();
                }
            }
        }

        #[inline]
        pub fn should_stop(&self) -> bool {
            self.interruption().is_some() || self.cutoff.is_some_and(|end| Instant::now() >= end)
        }

        pub fn stop_reason(&self) -> Option<Stop> {
            self.interruption().or_else(|| {
                self.cutoff
                    .filter(|&end| Instant::now() >= end)
                    .map(|_| Stop::Deadline)
            })
        }

        /// Check eligibility and stamp a result using the same clock sample.
        #[inline]
        pub(crate) fn checkpoint(&self) -> Result<Duration, Stop> {
            if let Some(reason) = self.interruption() {
                return Err(reason);
            }
            let now = Instant::now();
            if self.cutoff.is_some_and(|end| now >= end) {
                return Err(Stop::Deadline);
            }
            Ok(now.saturating_duration_since(self.started))
        }

        pub(crate) fn subscribe(&self, observer: &Weak<dyn Wake>) {
            let mut waiters = self
                .cancelled
                .waiters
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if self.cancelled.flag.load(Ordering::Acquire)
                || waiters.iter().any(|w| w.ptr_eq(observer))
            {
                return;
            }
            waiters.retain(|w| w.strong_count() != 0);
            waiters.push(observer.clone());
        }

        pub(crate) fn for_revision(mut self, revision: u64) -> Self {
            self.lease = Some(Arc::new(Lease {
                revision,
                state: AtomicU8::new(ACTIVE),
            }));
            self
        }

        pub(crate) fn retire(&self, reason: Stop) {
            if let Some(lease) = &self.lease {
                let state = match reason {
                    Stop::Superseded => SUPERSEDED,
                    Stop::Cancelled => CANCELLED,
                    _ => unreachable!(),
                };
                lease.state.store(state, Ordering::Release);
            }
        }

        #[inline]
        pub(crate) fn interruption(&self) -> Option<Stop> {
            match self
                .lease
                .as_ref()
                .map(|lease| lease.state.load(Ordering::Acquire))
            {
                Some(SUPERSEDED) => Some(Stop::Superseded),
                Some(CANCELLED) => Some(Stop::Cancelled),
                _ if self.cancelled.flag.load(Ordering::Acquire) => Some(Stop::Cancelled),
                _ => None,
            }
        }

        pub(crate) fn timing(&self, now: Instant) -> (Duration, Duration) {
            let overrun = self
                .deadline
                .map_or(Duration::ZERO, |end| now.saturating_duration_since(end));
            (now.saturating_duration_since(self.started), overrun)
        }
    }
}
mod service;
mod stream {
    use std::fmt;
    use std::io;
    use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use crate::{Budget, Quality, Search, Stop, Verified, budget::Wake, drive};

    /// Distinguishes a new input, a better result, and a terminal status even if
    /// the terminal result was already seen as an intermediate improvement.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Cursor {
        revision: u64,
        improvements: u64,
        stop: Option<Stop>,
    }

    /// Latest state only. Slow observers may skip intermediate improvements.
    /// A cancelled input has no executable result. A deadline can retain a plan
    /// already verified before the cutoff. Check `Stream::is_current` before use.
    #[derive(Debug)]
    pub struct Snapshot<P, S> {
        pub cursor: Cursor,
        pub revision: u64,
        pub improvements: u64,
        pub best: Option<Arc<Verified<P, S>>>,
        pub stop: Option<Stop>,
        pub elapsed: Duration,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum SubmitError {
        Stale { received: u64, current: u64 },
        Closed,
    }

    impl fmt::Display for SubmitError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::Stale { received, current } => {
                    write!(f, "revision {received} is not newer than {current}")
                }
                Self::Closed => f.write_str("planner stream is closed"),
            }
        }
    }

    impl std::error::Error for SubmitError {}

    /// One persistent search thread, one pending input, one current incumbent.
    /// Submitting is latest-wins, not FIFO. Every state change (including a
    /// correction at the same game tick) needs a strictly larger revision.
    /// Starts a fresh sequence on a new stream; never wrap revision numbers.
    pub struct Stream<I, P, S> {
        shared: Arc<Shared<I, P, S>>,
        worker: Option<JoinHandle<()>>,
        observer: Weak<dyn Wake>,
    }

    struct Shared<I, P, S> {
        mailbox: Mutex<Mailbox<I, P, S>>,
        work: Condvar,
        changed: Condvar,
    }

    struct Mailbox<I, P, S> {
        current: Option<Published<P, S>>,
        pending: Option<Job<I, P, S>>,
        closed: bool,
    }

    struct Job<I, P, S> {
        budget: Budget,
        input: I,
        hint: Option<Arc<Verified<P, S>>>,
    }

    struct Published<P, S> {
        budget: Budget,
        best: Option<Arc<Verified<P, S>>>,
        // An old candidate is never visible to callers. Keep one across an
        // interrupted rebuild, even when the worker already consumed its input.
        hint: Option<Arc<Verified<P, S>>>,
        improvements: u64,
        finished: Option<(Stop, Duration)>,
    }

    impl<P, S> Published<P, S> {
        fn status(&self) -> Option<Stop> {
            self.budget
                .interruption()
                .or_else(|| self.finished.map(|(reason, _)| reason))
                .or_else(|| self.budget.stop_reason())
        }

        fn snapshot(&self) -> Snapshot<P, S> {
            let stop = self.status();
            let revision = self.budget.revision();
            let improvements = self.improvements;
            Snapshot {
                cursor: Cursor {
                    revision,
                    improvements,
                    stop,
                },
                revision,
                improvements,
                best: match stop {
                    Some(Stop::Cancelled | Stop::Superseded) => None,
                    _ => self.best.clone(),
                },
                stop,
                elapsed: self
                    .finished
                    .map_or_else(|| self.budget.elapsed(), |(_, elapsed)| elapsed),
            }
        }
    }

    impl<I: Send, P: Send + Sync, S: Send + Sync> Wake for Shared<I, P, S> {
        fn wake(&self) {
            // Synchronize with the last snapshot check before Condvar::wait.
            drop(self.lock());
            self.changed.notify_all();
        }
    }

    impl<I, P, S> Shared<I, P, S> {
        fn lock(&self) -> MutexGuard<'_, Mailbox<I, P, S>> {
            self.mailbox.lock().unwrap_or_else(|e| e.into_inner())
        }

        fn next(&self) -> Option<Job<I, P, S>> {
            let mut mailbox = self.lock();
            while !mailbox.closed {
                if let Some(job) = mailbox.pending.take() {
                    return Some(job);
                }
                mailbox = self.work.wait(mailbox).unwrap_or_else(|e| e.into_inner());
            }
            None
        }

        fn publish(&self, plan: Arc<Verified<P, S>>) {
            let mut mailbox = self.lock();
            let Some(current) = &mut mailbox.current else {
                return;
            };
            if current.budget.revision() != plan.revision || current.finished.is_some() {
                return;
            }
            let Ok(elapsed) = current.budget.checkpoint() else {
                return;
            };
            if plan.quality == Quality::Perfect {
                current.finished = Some((Stop::Perfect, elapsed));
            }
            current.improvements += 1;
            let prior = (current.best.replace(plan), current.hint.take());
            drop(mailbox);
            self.changed.notify_all();
            drop(prior);
        }

        fn finish(&self, budget: &Budget, reason: Stop) {
            let mut mailbox = self.lock();
            let Some(current) = &mut mailbox.current else {
                return;
            };
            if budget.revision() != current.budget.revision() || current.finished.is_some() {
                return;
            }
            current.finished = Some((budget.stop_reason().unwrap_or(reason), budget.elapsed()));
            drop(mailbox);
            self.changed.notify_all();
        }

        fn close(&self) {
            let mut mailbox = self.lock();
            mailbox.closed = true;
            if let Some(current) = &mailbox.current {
                current.budget.retire(Stop::Cancelled);
            }
            let pending = mailbox.pending.take();
            drop(mailbox);
            self.work.notify_all();
            self.changed.notify_all();
            drop(pending);
        }
    }

    // Wake readers even if a search or its constructor unwinds.
    struct Worker<I, P, S>(Arc<Shared<I, P, S>>);

    impl<I, P, S> Drop for Worker<I, P, S> {
        fn drop(&mut self) {
            self.0.close();
        }
    }

    impl<I: Send + 'static, P: Send + Sync + 'static, S: Ord + Send + Sync + 'static> Stream<I, P, S> {
        /// The optional previous incumbent is a hint, *not* a reusable proof.
        /// The engine must adapt it to the new state and return it through
        /// `Step::Candidate` for fresh verification. The builder may own caches.
        pub fn spawn_with_hint<D, F>(mut build: F) -> io::Result<Self>
        where
            D: Search<Plan = P, Score = S>,
            F: FnMut(I, &Budget, Option<&Verified<P, S>>) -> D + Send + 'static,
        {
            let shared = Arc::new(Shared {
                mailbox: Mutex::new(Mailbox {
                    current: None,
                    pending: None,
                    closed: false,
                }),
                work: Condvar::new(),
                changed: Condvar::new(),
            });
            let worker = Worker(shared.clone());
            let handle = thread::Builder::new()
                .name("dtnext-plan-stream".into())
                .spawn(move || {
                    // Keep the guard (not just its Arc field) alive until the worker exits.
                    let guard = worker;
                    let shared = &guard.0;
                    while let Some(Job {
                        input,
                        budget,
                        hint,
                    }) = shared.next()
                    {
                        if let Some(reason) = budget.stop_reason() {
                            shared.finish(&budget, reason);
                            continue;
                        }
                        let mut engine = build(input, &budget, hint.as_deref());
                        drop(hint);
                        let stats = drive(&mut engine, &budget, |v| {
                            let plan = Arc::new(v);
                            shared.publish(plan.clone());
                            plan
                        });
                        shared.finish(&budget, stats.stop);
                    }
                })?;
            let observer = Arc::downgrade(&(shared.clone() as Arc<dyn Wake>));
            Ok(Self {
                shared,
                worker: Some(handle),
                observer,
            })
        }
    }

    impl<I, P, S> Stream<I, P, S> {
        /// Atomically clear the prior plan, retire the running budget, and replace
        /// any unstarted input. User destructors never run under the mailbox lock.
        pub fn submit(&self, revision: u64, input: I, budget: Budget) -> Result<(), SubmitError> {
            self.replace(revision, Some(input), budget)
        }

        /// No input is needed if the request ran out of time reconstructing its
        /// observation. Still retire the old plan and publish a terminal deadline.
        pub(crate) fn replace(
            &self,
            revision: u64,
            input: Option<I>,
            budget: Budget,
        ) -> Result<(), SubmitError> {
            debug_assert!(input.is_some() || budget.should_stop());
            let budget = budget.for_revision(revision);
            let mut mailbox = self.shared.lock();
            if mailbox.closed {
                return Err(SubmitError::Closed);
            }
            if let Some(current) = &mailbox.current {
                let previous = current.budget.revision();
                if revision <= previous {
                    return Err(SubmitError::Stale {
                        received: revision,
                        current: previous,
                    });
                }
            }
            budget.subscribe(&self.observer);
            let old = mailbox.current.take();
            let hint = old.as_ref().and_then(|current| {
                let value = if current.budget.interruption().is_none() {
                    current.best.as_ref().or(current.hint.as_ref()).cloned()
                } else {
                    None
                };
                current.budget.retire(Stop::Superseded);
                value
            });
            let finished = budget
                .stop_reason()
                .map(|reason| (reason, budget.elapsed()));
            mailbox.current = Some(Published {
                budget: budget.clone(),
                best: None,
                hint: hint.clone(),
                improvements: 0,
                finished,
            });
            let displaced = mailbox.pending.take();
            if finished.is_none() {
                mailbox.pending = Some(Job {
                    budget,
                    input: input.expect("live inputs require a search"),
                    hint,
                });
            }
            drop(mailbox);
            if finished.is_none() {
                self.shared.work.notify_one();
            }
            self.shared.changed.notify_all();
            drop((displaced, old));
            Ok(())
        }

        /// A late cancel for an old revision cannot cancel the replacement.
        /// Also invalidates a result that already completed.
        pub fn cancel(&self, revision: u64) -> bool {
            let mut mailbox = self.shared.lock();
            let Some(current) = &mut mailbox.current else {
                return false;
            };
            if current.budget.revision() != revision || current.status() == Some(Stop::Cancelled) {
                return false;
            }
            current.budget.retire(Stop::Cancelled);
            current.finished = Some((Stop::Cancelled, current.budget.elapsed()));
            let prior = (current.best.take(), current.hint.take());
            let pending = mailbox.pending.take();
            drop(mailbox);
            self.shared.changed.notify_all();
            drop((prior, pending));
            true
        }

        pub fn snapshot(&self) -> Option<Snapshot<P, S>> {
            let mailbox = self.shared.lock();
            if mailbox.closed {
                return None;
            }
            mailbox.current.as_ref().map(Published::snapshot)
        }

        /// Check the actual incumbent, not merely a revision number which another
        /// stream might also use. Recheck the observation at the execution boundary.
        pub fn is_current(&self, plan: &Arc<Verified<P, S>>) -> bool {
            let mailbox = self.shared.lock();
            !mailbox.closed
                && mailbox.current.as_ref().is_some_and(|current| {
                    current.budget.interruption().is_none()
                        && current
                            .best
                            .as_ref()
                            .is_some_and(|best| Arc::ptr_eq(best, plan))
                })
        }

        /// Wait until the cursor changes. `None` means the reader's own absolute
        /// deadline elapsed or the stream closed. Even if an engine blocks,
        /// readers can observe a deadline at the computation cutoff.
        pub fn wait(
            &self,
            since: Option<Cursor>,
            until: Option<Instant>,
        ) -> Option<Snapshot<P, S>> {
            let mut mailbox = self.shared.lock();
            while !mailbox.closed {
                let mut deadline = None;
                if let Some(current) = &mailbox.current {
                    let snapshot = current.snapshot();
                    if Some(snapshot.cursor) != since {
                        return Some(snapshot);
                    }
                    if snapshot.stop.is_none() {
                        deadline = current.budget.cutoff();
                    }
                }
                mailbox = match deadline.into_iter().chain(until).min() {
                    Some(at) => {
                        let now = Instant::now();
                        if now >= at {
                            if deadline == Some(at) {
                                continue;
                            }
                            return None;
                        }
                        self.shared
                            .changed
                            .wait_timeout(mailbox, at - now)
                            .unwrap_or_else(|e| e.into_inner())
                            .0
                    }
                    None => self
                        .shared
                        .changed
                        .wait(mailbox)
                        .unwrap_or_else(|e| e.into_inner()),
                };
            }
            None
        }

        pub(crate) fn close(&self) {
            self.shared.close();
        }

        /// Cancel pending work and wait for a cooperative engine to exit. Dropping
        /// a stream requests cancellation but deliberately does not block the caller.
        pub fn shutdown(mut self) -> thread::Result<()> {
            self.shared.close();
            self.worker.take().expect("live worker").join()
        }
    }

    impl<I, P, S> Drop for Stream<I, P, S> {
        fn drop(&mut self) {
            self.shared.close();
        }
    }
}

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
        // Replay and scoring may have crossed the publication cutoff.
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
