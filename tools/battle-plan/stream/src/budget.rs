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
            self.cutoff = Some(previous.min(deadline.checked_sub(reserve).unwrap_or(self.started)));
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
        if self.cancelled.flag.load(Ordering::Acquire) || waiters.iter().any(|w| w.ptr_eq(observer))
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
