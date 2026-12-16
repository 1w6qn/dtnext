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
    pub fn spawn<D, F>(mut build: F) -> io::Result<Self>
    where
        D: Search<Plan = P, Score = S>,
        F: FnMut(I, &Budget) -> D + Send + 'static,
    {
        Self::spawn_with_hint(move |input, budget, _| build(input, budget))
    }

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
    pub fn wait(&self, since: Option<Cursor>, until: Option<Instant>) -> Option<Snapshot<P, S>> {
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
