use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use clap::Parser;
use hdrhistogram::Histogram;
use http_body_util::{BodyExt, Full};
use hyper::header::HeaderValue;
use hyper::Request;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

type BenchClient = Client<hyper_util::client::legacy::connect::HttpConnector, Full<Bytes>>;

#[derive(Debug, Parser)]
#[command(
    name = "dtnext-bench",
    about = "DoctorateNext load generator (single endpoint, or M1 mixed multi-player)"
)]
struct Args {
    /// 单端点模式：target URL（--mix 时忽略）
    #[arg(long, default_value = "http://127.0.0.1:8443/general/v1/server_time")]
    url: String,
    /// HTTP method
    #[arg(long, default_value = "GET")]
    method: String,
    /// request body (POST)
    #[arg(long)]
    body: Option<String>,
    /// request body 从文件读（避免 shell 引号转义问题）
    #[arg(long)]
    body_file: Option<String>,
    /// 总请求数上限（0 = 按 duration 压满）
    #[arg(long, default_value_t = 0)]
    requests: u64,
    /// request header，形如 "uid: 1"（可重复；单端点模式或无 uid 轮转时使用）
    #[arg(long = "header")]
    headers: Vec<String>,
    /// concurrent connections
    #[arg(long, default_value_t = 32)]
    connections: usize,
    /// duration in seconds
    #[arg(long, default_value_t = 5)]
    duration: u64,
    /// 混合负载 spec（JSON 文件）；设置后按 weight 轮转请求
    #[arg(long)]
    mix: Option<String>,
    /// 混合负载 base URL（拼到 spec 的 path 前）
    #[arg(long, default_value = "http://127.0.0.1:19100")]
    base_url: String,
    /// dev 鉴权 uid 数量（0 = 不轮转；>0 时每请求轮换 uid，secret 用 --secret）
    #[arg(long, default_value_t = 0)]
    uid_count: u64,
    #[arg(long, default_value = "p")]
    uid_prefix: String,
    #[arg(long, default_value = "1")]
    secret: String,
    /// 预热秒数：不计入统计（让玩家状态物化、响应缓存变热）
    #[arg(long, default_value_t = 0)]
    warmup: u64,
    /// 全局限速：每秒总请求数（0 = 不限）；用于按真实客户端轮询频率压测
    #[arg(long, default_value_t = 0)]
    rate: u64,
    /// 将预热和正式测量统计另存为 JSON，延迟单位为微秒
    #[arg(long)]
    json_out: Option<std::path::PathBuf>,
}

#[derive(Debug, Deserialize)]
struct MixSpec {
    #[serde(default)]
    requests: Vec<MixRequest>,
}

#[derive(Debug, Deserialize)]
struct MixRequest {
    name: String,
    #[serde(default = "default_method")]
    method: String,
    path: String,
    #[serde(default = "default_weight")]
    weight: u32,
    #[serde(default)]
    body: Value,
    #[serde(default = "default_true")]
    auth: bool,
    /// 每请求固定 header，形如 "Accept-Encoding: gzip"（可重复）
    #[serde(default)]
    headers: Vec<String>,
}

fn default_method() -> String {
    "POST".to_string()
}

fn default_weight() -> u32 {
    1
}

fn default_true() -> bool {
    true
}

struct Op {
    name: String,
    auth: bool,
    template: Option<Request<Full<Bytes>>>,
}

impl Op {
    fn request(
        &self,
        uid_prefix: &str,
        uid_no: Option<u64>,
        secret: Option<&HeaderValue>,
    ) -> Option<Request<Full<Bytes>>> {
        let mut req = self.template.clone()?;
        if let Some(uid_no) = uid_no {
            let uid = HeaderValue::try_from(format!("{uid_prefix}{uid_no}")).ok()?;
            let headers = req.headers_mut();
            headers.try_append("uid", uid).ok()?;
            headers.try_append("secret", secret?.clone()).ok()?;
        }
        Some(req)
    }
}

fn request_template(
    method: &str,
    uri: &str,
    headers: &[String],
    body: Bytes,
) -> Option<Request<Full<Bytes>>> {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers.iter().filter_map(|item| item.split_once(':')) {
        builder = builder.header(name.trim(), value.trim());
    }
    // 无效请求仍在轮到该操作时按连接计入失败。
    builder.body(Full::new(body)).ok()
}

async fn drain_body(mut body: hyper::body::Incoming) -> Result<(), hyper::Error> {
    while let Some(frame) = body.frame().await {
        frame?;
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PhaseStats {
    ok: u64,
    failed: u64,
    scheduled: Option<u64>,
    missed: u64,
    elapsed_seconds: f64,
    rps: f64,
    operations: Vec<OperationStats>,
}

#[derive(Serialize)]
struct OperationStats {
    name: String,
    ok: u64,
    failed: u64,
    missed: u64,
    rps: f64,
    #[serde(flatten)]
    latency: Option<Latency>,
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

#[tokio::main]
async fn main_inner() -> anyhow::Result<()> {
    let args = Args::parse();
    let (ops, schedule) = build_ops(&args)?;
    let ops = Arc::new(ops);
    let schedule = Arc::new(schedule);
    let client: BenchClient = Client::builder(TokioExecutor::new()).build_http();

    let warmup = if args.warmup > 0 {
        let warm = run_phase(
            &args,
            &client,
            Arc::clone(&ops),
            Arc::clone(&schedule),
            args.json_out.is_some(),
            Duration::from_secs(args.warmup),
        )
        .await;
        println!(
            "warmup: ok={} failed={} elapsed={:.2}s",
            warm.ok, warm.failed, warm.elapsed_seconds
        );
        Some(warm)
    } else {
        None
    };
    let stats = run_phase(
        &args,
        &client,
        Arc::clone(&ops),
        Arc::clone(&schedule),
        true,
        Duration::from_secs(args.duration),
    )
    .await;

    println!(
        "ok={} failed={} missed={} elapsed={:.3}s rps={:.0} ops={} uids={}",
        stats.ok,
        stats.failed,
        stats.missed,
        stats.elapsed_seconds,
        stats.rps,
        ops.len(),
        args.uid_count
    );
    for op in &stats.operations {
        if let Some(latency) = &op.latency {
            println!(
                "{:<18} ok={:<8} failed={} missed={} rps={:<9.0} p50={:>6}us p90={:>6}us p95={:>6}us p99={:>6}us max={:>7}us",
                op.name, op.ok, op.failed, op.missed, op.rps, latency.p50_us, latency.p90_us,
                latency.p95_us, latency.p99_us, latency.max_us
            );
        } else {
            println!("{:<18} ok={} failed={} missed={} (no latency samples)", op.name, op.ok, op.failed, op.missed);
        }
    }
    if let Some(path) = &args.json_out {
        let report = json!({"warmup": warmup, "measurement": stats});
        std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
    }
    Ok(())
}

fn build_ops(args: &Args) -> anyhow::Result<(Vec<Op>, Vec<usize>)> {
    let Some(path) = &args.mix else {
        let body = match &args.body_file {
            Some(path) => Bytes::from(std::fs::read(path)?),
            None => Bytes::from(args.body.clone().unwrap_or_default().into_bytes()),
        };
        let method = args.method.to_uppercase();
        let op = Op {
            name: format!("{method} {}", args.url),
            template: request_template(&method, &args.url, &args.headers, body),
            auth: true,
        };
        return Ok((vec![op], vec![0]));
    };

    let text = std::fs::read_to_string(path)?;
    let spec: MixSpec = dtnext_json::from_str(&text)?;
    anyhow::ensure!(!spec.requests.is_empty(), "mix spec has no requests");
    let base = args.base_url.trim_end_matches('/');
    let mut ops = Vec::with_capacity(spec.requests.len());
    let mut schedule = Vec::new();
    for (idx, req) in spec.requests.iter().enumerate() {
        anyhow::ensure!(req.weight > 0, "request weight must be > 0");
        let body = if req.body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(serde_json::to_vec(&req.body)?)
        };
        ops.push(Op {
            name: req.name.clone(),
            template: request_template(
                &req.method.to_uppercase(),
                &format!("{base}{}", req.path),
                &req.headers,
                body,
            ),
            auth: req.auth,
        });
        for _ in 0..req.weight {
            schedule.push(idx);
        }
    }
    Ok((ops, schedule))
}

struct PhaseRequests {
    deadline: Instant,
    limit: u64,
    scheduled: Option<u64>,
    next_sequence: AtomicU64,
    next_slot: Option<Mutex<Instant>>,
    interval: Duration,
}

impl PhaseRequests {
    async fn next(&self) -> Option<(u64, Instant)> {
        let (sequence, slot) = {
            let next = self
                .next_slot
                .as_ref()
                .map(|pacer| pacer.lock().expect("pacer"));
            let now = Instant::now();
            // Keep the fixed arrival clock even when all connections are busy.
            let slot = next.as_deref().copied().unwrap_or(now);
            if slot >= self.deadline
                || self.scheduled.is_some_and(|count| self.next_sequence.load(Ordering::Relaxed) >= count)
            {
                if self.limit > 0 && self.next_sequence.load(Ordering::Relaxed) >= self.limit {
                    return None;
                }
                // 限速时最后一个时间槽可能早于截止；统计仍覆盖完整的测量时间。
                (None, self.deadline)
            } else {
                let seq = self.next_sequence.fetch_add(1, Ordering::Relaxed);
                if self.limit > 0 && seq >= self.limit {
                    return None;
                }
                if let Some(mut next) = next {
                    *next = slot + self.interval;
                }
                (Some(seq), slot)
            }
        };
        if slot > Instant::now() {
            tokio::time::sleep_until(slot.into()).await;
        }
        sequence.filter(|_| self.start_time().is_some()).map(|seq| (seq, slot))
    }

    fn start_time(&self) -> Option<Instant> {
        let now = Instant::now();
        (now < self.deadline).then_some(now)
    }
}

const LATENCY_BATCH_SIZE: usize = 64;

// 每个连接仅暂存固定数量的原始样本，避免按连接复制整组直方图。
struct LatencyBatch<'a> {
    histograms: &'a Mutex<Vec<Histogram<u64>>>,
    samples: Vec<(usize, u64)>,
}

impl LatencyBatch<'_> {
    fn record(&mut self, op: usize, micros: u64) {
        self.samples.push((op, micros));
        if self.samples.len() == LATENCY_BATCH_SIZE {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if self.samples.is_empty() {
            return;
        }
        let samples = self.samples.drain(..);
        if let Ok(mut histograms) = self.histograms.lock() {
            for (op, micros) in samples {
                let _ = histograms[op].record(micros);
            }
        }
    }
}

impl Drop for LatencyBatch<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

async fn run_phase(
    args: &Args,
    client: &BenchClient,
    ops: Arc<Vec<Op>>,
    schedule: Arc<Vec<usize>>,
    record: bool,
    duration: Duration,
) -> PhaseStats {
    let hist = Arc::new(Mutex::new(
        (0..ops.len())
            .map(|_| Histogram::<u64>::new(3).expect("histogram"))
            .collect::<Vec<_>>(),
    ));
    let ok = Arc::new((0..ops.len()).map(|_| AtomicU64::new(0)).collect::<Vec<_>>());
    let failed = Arc::new(
        (0..ops.len())
            .map(|_| AtomicU64::new(0))
            .collect::<Vec<_>>(),
    );
    let uid_seq = Arc::new(AtomicU64::new(0));
    let uid_count = (args.uid_count > 0).then_some(args.uid_count);
    let secret = HeaderValue::try_from(args.secret.as_str()).ok();
    let start = Instant::now();
    let scheduled = (args.rate > 0).then(|| {
        let count = duration.as_nanos().saturating_mul(args.rate as u128).div_ceil(1_000_000_000);
        count.min(if args.requests > 0 { args.requests as u128 } else { u64::MAX as u128 }) as u64
    });
    let requests = Arc::new(PhaseRequests {
        deadline: start + duration,
        limit: args.requests,
        scheduled,
        next_sequence: AtomicU64::new(0),
        next_slot: (args.rate > 0).then(|| Mutex::new(start)),
        interval: Duration::from_secs_f64(1.0 / args.rate.max(1) as f64).max(Duration::from_nanos(1)),
    });

    let mut tasks = Vec::with_capacity(args.connections);
    for _ in 0..args.connections {
        let client = client.clone();
        let ops = Arc::clone(&ops);
        let schedule = Arc::clone(&schedule);
        let hist = Arc::clone(&hist);
        let ok = Arc::clone(&ok);
        let failed = Arc::clone(&failed);
        let requests = Arc::clone(&requests);
        let uid_seq = Arc::clone(&uid_seq);
        let uid_prefix = args.uid_prefix.clone();
        let secret = secret.clone();
        tasks.push(tokio::spawn(async move {
            let mut latency = LatencyBatch {
                histograms: &hist,
                samples: Vec::with_capacity(if record { LATENCY_BATCH_SIZE } else { 0 }),
            };
            while let Some((seq, slot)) = requests.next().await {
                let op_idx = schedule[(seq as usize) % schedule.len()];
                let op = &ops[op_idx];
                let uid_no = uid_count
                    .filter(|_| op.auth)
                    .map(|count| uid_seq.fetch_add(1, Ordering::Relaxed) % count);
                let Some(req) = op.request(&uid_prefix, uid_no, secret.as_ref()) else {
                    failed[op_idx].fetch_add(1, Ordering::Relaxed);
                    break;
                };
                let Some(started) = requests.start_time() else {
                    break;
                };
                match client.request(req).await {
                    Ok(resp) => {
                        let status = resp.status();
                        let complete = drain_body(resp.into_body()).await.is_ok();
                        if status.is_success() && complete {
                            ok[op_idx].fetch_add(1, Ordering::Relaxed);
                            if record {
                                let begin = if requests.next_slot.is_some() { slot } else { started };
                                let micros = begin.elapsed().as_micros().max(1) as u64;
                                latency.record(op_idx, micros);
                            }
                        } else {
                            failed[op_idx].fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(_) => {
                        failed[op_idx].fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }));
    }
    for task in tasks {
        let _ = task.await;
    }
    let elapsed_seconds = start.elapsed().as_secs_f64().max(0.001);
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
        .zip(hist.lock().expect("histograms").iter())
        .enumerate()
        .map(|(index, (op, hist))| {
            let ok = ok[index].load(Ordering::Relaxed);
            let failed = failed[index].load(Ordering::Relaxed);
            OperationStats {
            name: op.name.clone(),
            ok,
            failed,
            missed: per_op[index].saturating_sub(ok + failed),
            rps: ok as f64 / elapsed_seconds,
            latency: (!hist.is_empty()).then(|| Latency {
                p50_us: hist.value_at_quantile(0.50),
                p90_us: hist.value_at_quantile(0.90),
                p95_us: hist.value_at_quantile(0.95),
                p99_us: hist.value_at_quantile(0.99),
                max_us: hist.max(),
            }),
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

fn main() -> std::process::ExitCode {
    dtnext_log::cli("dtnext-bench", main_inner)
}
