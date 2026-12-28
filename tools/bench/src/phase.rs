use super::{
    metrics::{PhaseMetrics, PhaseStats},
    pacing::PhaseRequests,
    reply::{Failure, Received},
    Args, BenchClient, Op,
};
use hyper::header::HeaderValue;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

pub(super) async fn run_phase(
    args: &Args,
    client: &BenchClient,
    ops: Arc<Vec<Op>>,
    schedule: Arc<Vec<usize>>,
    record: bool,
    seconds: u64,
) -> anyhow::Result<PhaseStats> {
    let metrics = Arc::new(PhaseMetrics::new(ops.len(), args.rate > 0 && record));
    let uid_seq = Arc::new(AtomicU64::new(0));
    let uid_count = (args.uid_count > 0).then_some(args.uid_count);
    let secret = HeaderValue::try_from(args.secret.as_str()).ok();
    let start = Instant::now();

    let timeout = Duration::from_millis(args.timeout_ms);
    let (requests, scheduled) = PhaseRequests::new(args, start, seconds)?;
    let requests = Arc::new(requests);

    let mut tasks = Vec::with_capacity(args.connections);
    for _ in 0..args.connections {
        let client = client.clone();
        let ops = Arc::clone(&ops);
        let schedule = Arc::clone(&schedule);
        let metrics = Arc::clone(&metrics);
        let requests = Arc::clone(&requests);
        let uid_seq = Arc::clone(&uid_seq);
        let uid_prefix = args.uid_prefix.clone();
        let secret = secret.clone();
        tasks.push(tokio::spawn(async move {
            let mut local = metrics.connection(ops.len(), record);
            while let Some((seq, slot)) = requests.next().await {
                let op_idx = schedule[(seq as usize) % schedule.len()];
                let op = &ops[op_idx];
                let uid_no = uid_count
                    .filter(|_| op.auth)
                    .map(|count| uid_seq.fetch_add(1, Ordering::Relaxed) % count);
                let Some(req) = op.request(&uid_prefix, uid_no, secret.as_ref()) else {
                    local.failed(op_idx, Failure::InvalidRequest);
                    break;
                };
                let Some(started) = requests.start_time() else {
                    break;
                };
                let received = tokio::time::timeout(timeout, async {
                    let resp = client.request(req).await.map_err(|_| Failure::Transport)?;
                    Received::read(resp, !op.assertions.is_empty()).await
                })
                .await
                .unwrap_or(Err(Failure::Timeout));
                match received.and_then(|reply| reply.verify(&op.assertions)) {
                    Ok(end) => {
                        let begin = if scheduled.is_some() { slot } else { started };
                        local.succeeded(op_idx, begin, started, end, record);
                    }
                    Err(kind) => local.failed(op_idx, kind),
                }
            }
        }));
    }
    for task in tasks {
        task.await?;
    }
    let elapsed_seconds = start.elapsed().as_secs_f64();
    anyhow::ensure!(
        elapsed_seconds > 0.0,
        "测量时间低于时钟分辨率，无法计算吞吐量"
    );

    Ok(metrics.summarize(&ops, &schedule, scheduled, elapsed_seconds))
}
