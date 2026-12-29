//! Optional, payload-free measurements for a local desktop save read.
use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Debug, Default, Clone, Copy, Serialize)]
#[serde(tag = "state", content = "micros", rename_all = "camelCase")]
pub enum Phase {
    #[default]
    NotRun,
    Unmeasured,
    Measured(u64),
}

impl Phase {
    pub fn observe<T>(phase: Option<&mut Self>, action: impl FnOnce() -> T) -> T {
        let Some(phase) = phase else { return action() };
        let start = Instant::now();
        let value = action();
        let observed = micros(start.elapsed());
        *phase = Self::Measured(match *phase {
            Self::Measured(previous) => previous.saturating_add(observed),
            _ => observed,
        });
        value
    }
}

pub fn micros(duration: Duration) -> u64 {
    duration.as_micros().try_into().unwrap_or(u64::MAX)
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartitionTiming {
    pub id: String,
    pub queue_us: u64,
    pub shard_us: u64,
    pub database: Phase,
    pub rules: Phase,
    pub response_json_us: Option<u64>,
}
