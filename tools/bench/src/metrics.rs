use super::{
    reply::{Failure, Failures},
    Op,
};
use hdrhistogram::Histogram;
use serde::Serialize;
use std::{sync::Mutex, time::Instant};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PhaseStats {
    ok: u64,
    failed: u64,
    scheduled: Option<u64>,
    missed: u64,
    elapsed_seconds: f64,
    rps: f64,
    operations: Vec<OperationStats>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OperationStats {
    name: String,
    ok: u64,
    failed: u64,
    failures: Failures,
    json_assertions: usize,
    missed: u64,
    rps: f64,
    #[serde(flatten)]
    latency: Option<Latency>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dispatch_delay: Option<Latency>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_latency: Option<Latency>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Latency {
    p50_us: u64,
    p90_us: u64,
    p95_us: u64,
    p99_us: u64,
    max_us: u64,
}

impl Latency {
    fn from_histogram(hist: &Histogram<u64>) -> Option<Self> {
        (!hist.is_empty()).then(|| Self {
            p50_us: hist.value_at_quantile(0.50),
            p90_us: hist.value_at_quantile(0.90),
            p95_us: hist.value_at_quantile(0.95),
            p99_us: hist.value_at_quantile(0.99),
            max_us: hist.max(),
        })
    }
}

impl PhaseStats {
    pub(super) fn print_warmup(&self) {
        println!(
            "warmup: ok={} failed={} elapsed={:.2}s",
            self.ok, self.failed, self.elapsed_seconds
        );
    }
    pub(super) fn print(&self, uid_count: u64) {
        println!(
            "ok={} failed={} missed={} elapsed={:.3}s rps={:.0} ops={} uids={}",
            self.ok,
            self.failed,
            self.missed,
            self.elapsed_seconds,
            self.rps,
            self.operations.len(),
            uid_count
        );
        for op in &self.operations {
            if let Some(latency) = &op.latency {
                println!(
                "{:<18} ok={:<8} failed={} missed={} rps={:<9.0} p50={:>6}us p90={:>6}us p95={:>6}us p99={:>6}us max={:>7}us",
                op.name, op.ok, op.failed, op.missed, op.rps, latency.p50_us, latency.p90_us,
                latency.p95_us, latency.p99_us, latency.max_us
            );
                if let (Some(delay), Some(request)) = (&op.dispatch_delay, &op.request_latency) {
                    println!(
                        "  dispatch p50={}us p99={}us request p50={}us p99={}us",
                        delay.p50_us, delay.p99_us, request.p50_us, request.p99_us
                    );
                }
            } else {
                println!(
                    "{:<18} ok={} failed={} missed={} (no latency samples)",
                    op.name, op.ok, op.failed, op.missed
                );
            }
        }
    }
}

pub(super) struct PhaseMetrics(Mutex<Vec<OperationMetrics>>);

impl PhaseMetrics {
    pub(super) fn new(ops: usize, paced: bool) -> Self {
        Self(Mutex::new(
            (0..ops)
                .map(|_| {
                    let histogram = || Histogram::<u64>::new(3).expect("histogram");
                    OperationMetrics {
                        counts: RequestCounts::default(),
                        total: histogram(),
                        paced: paced.then(|| (histogram(), histogram())),
                    }
                })
                .collect::<Vec<_>>(),
        ))
    }
    pub(super) fn connection(&self, ops: usize, record: bool) -> ConnectionMetrics<'_> {
        ConnectionMetrics {
            shared: &self.0,
            counts: vec![RequestCounts::default(); ops],
            samples: Vec::with_capacity(if record { LATENCY_BATCH_SIZE } else { 0 }),
        }
    }
    pub(super) fn summarize(
        &self,
        ops: &[Op],
        schedule: &[usize],
        scheduled: Option<u64>,
        elapsed_seconds: f64,
    ) -> PhaseStats {
        let mut per_op = vec![0; ops.len()];
        if let Some(scheduled) = scheduled {
            let cycles = scheduled / schedule.len() as u64;
            let remainder = (scheduled % schedule.len() as u64) as usize;
            for (index, &op) in schedule.iter().enumerate() {
                per_op[op] += cycles + u64::from(index < remainder);
            }
        }
        let operations: Vec<_> = ops
            .iter()
            .zip(self.0.lock().expect("operation metrics").iter())
            .enumerate()
            .map(|(index, (op, hist))| {
                let RequestCounts { ok, failures } = hist.counts;
                let failed = failures.total();
                OperationStats {
                    name: op.name.clone(),
                    ok,
                    failed,
                    failures,
                    json_assertions: op.assertions.len(),
                    missed: per_op[index].saturating_sub(ok + failed),
                    rps: ok as f64 / elapsed_seconds,
                    latency: Latency::from_histogram(&hist.total),
                    dispatch_delay: hist
                        .paced
                        .as_ref()
                        .and_then(|(h, _)| Latency::from_histogram(h)),
                    request_latency: hist
                        .paced
                        .as_ref()
                        .and_then(|(_, h)| Latency::from_histogram(h)),
                }
            })
            .collect();
        let ok = operations.iter().map(|op| op.ok).sum::<u64>();
        PhaseStats {
            ok,
            failed: operations.iter().map(|op| op.failed).sum(),
            scheduled,
            missed: operations.iter().map(|op| op.missed).sum(),
            elapsed_seconds,
            rps: ok as f64 / elapsed_seconds,
            operations,
        }
    }
}

const LATENCY_BATCH_SIZE: usize = 64;

#[derive(Clone, Copy, Default)]
struct RequestCounts {
    ok: u64,
    failures: Failures,
}

struct OperationMetrics {
    counts: RequestCounts,
    total: Histogram<u64>,
    paced: Option<(Histogram<u64>, Histogram<u64>)>,
}

// 每个连接仅暂存固定数量的原始样本，避免按连接复制整组直方图。
pub(super) struct ConnectionMetrics<'a> {
    shared: &'a Mutex<Vec<OperationMetrics>>,
    counts: Vec<RequestCounts>,
    samples: Vec<(usize, u64, u64)>,
}

impl ConnectionMetrics<'_> {
    pub(super) fn failed(&mut self, op: usize, kind: Failure) {
        self.counts[op].failures.add(kind);
    }
    pub(super) fn succeeded(
        &mut self,
        op: usize,
        slot: Instant,
        started: Instant,
        end: Instant,
        record: bool,
    ) {
        self.counts[op].ok += 1;
        if !record {
            return;
        }
        let total = end.duration_since(slot).as_nanos() as u64;
        let delay = started.duration_since(slot).as_nanos() as u64;
        self.samples.push((op, total, delay));
        if self.samples.len() == LATENCY_BATCH_SIZE {
            self.flush(&[]);
        }
    }

    fn flush(&mut self, counts: &[RequestCounts]) {
        let samples = self.samples.drain(..);
        if let Ok(mut shared) = self.shared.lock() {
            for (op, local) in shared.iter_mut().zip(counts) {
                op.counts.ok += local.ok;
                op.counts.failures.merge(local.failures);
            }
            for (op, total, delay) in samples {
                let hist = &mut shared[op];
                let _ = hist.total.record((total / 1000).max(1));
                if let Some((dispatch, request)) = &mut hist.paced {
                    let _ = dispatch.record(delay / 1000);
                    let _ = request.record(((total - delay) / 1000).max(1));
                }
            }
        }
    }
}

impl Drop for ConnectionMetrics<'_> {
    fn drop(&mut self) {
        let counts = std::mem::take(&mut self.counts);
        self.flush(&counts);
    }
}
