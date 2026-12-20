use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use bytes::Bytes;
use clap::Parser;
use hdrhistogram::Histogram;
use http_body_util::Full;
use hyper::header::HeaderValue;
use hyper::Request;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::oneshot;

mod reply;
use reply::{Assertion, Failure, Failures, Received};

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
    /// 全局每秒请求数（0 表示不限速）。限速时总延迟从计划时刻起算，
    /// dispatchDelay 为发送前等待，requestLatency 为发起请求至读完响应的耗时。
    #[arg(long, default_value_t = 0)]
    rate: u64,
    /// 定速时每槽末尾最多忙等的微秒数，降低唤醒偏差但占用发压端 CPU。0 表示只休眠。
    #[arg(long, default_value_t = 0, requires = "rate")]
    pace_spin_us: u64,
    /// 单次连接与收完响应的总超时，超时不重试。
    #[arg(long, default_value_t = 5000, value_parser = clap::value_parser!(u64).range(1..=120000))]
    timeout_ms: u64,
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
    /// 可选业务回执检查；省略时仅检验 HTTP 状态及响应读完。
    #[serde(default)]
    assertions: Vec<Assertion>,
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
    assertions: Vec<Assertion>,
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
    failures: Failures,
    #[serde(rename = "jsonAssertions")]
    json_assertions: usize,
    missed: u64,
    rps: f64,
    #[serde(flatten)]
    latency: Option<Latency>,
    #[serde(rename = "dispatchDelay", skip_serializing_if = "Option::is_none")]
    dispatch_delay: Option<Latency>,
    #[serde(rename = "requestLatency", skip_serializing_if = "Option::is_none")]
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
        .await?;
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
    .await?;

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
            if let (Some(delay), Some(request)) = (&op.dispatch_delay, &op.request_latency) {
                println!("  dispatch p50={}us p99={}us request p50={}us p99={}us",
                    delay.p50_us, delay.p99_us, request.p50_us, request.p99_us);
            }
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
            assertions: Vec::new(),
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
        anyhow::ensure!(req.assertions.len() <= 16 && req.assertions.iter().all(Assertion::validate),
            "invalid response assertions for operation {}", req.name);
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
            assertions: req.assertions.clone(),
        });
        for _ in 0..req.weight {
            schedule.push(idx);
        }
    }
    Ok((ops, schedule))
}

type SlotRequest = oneshot::Sender<(u64, Instant)>;

// 每个空闲连接只申请一个时间槽。用独立线程等待绝对时刻，避免异步定时器
// 把多个短间隔合并唤醒。连接全部忙碌时保留原计划时刻，积压仍计入延迟。
fn start_pacer(
    start: Instant,
    deadline: Instant,
    rate: u64,
    scheduled: u64,
    limit: u64,
    spin: Duration,
) -> mpsc::Sender<SlotRequest> {
    let (tx, rx) = mpsc::channel::<SlotRequest>();
    std::thread::spawn(move || {
        for seq in 0..scheduled {
            let Ok(reply) = rx.recv() else { return };
            let nanos = (seq % rate) as u128 * 1_000_000_000 / rate as u128;
            let slot = start + Duration::new(seq / rate, nanos as u32);
            if let Some(wait) = slot.checked_duration_since(Instant::now()) {
                let sleep = wait.saturating_sub(spin);
                if !sleep.is_zero() {
                    std::thread::sleep(sleep);
                }
                while !spin.is_zero() && Instant::now() < slot {
                    std::hint::spin_loop();
                }
            }
            if Instant::now() >= deadline {
                return;
            }
            let _ = reply.send((seq, slot));
        }
        // 测量窗口也要覆盖最后一槽至截止的空档。
        if limit == 0 || scheduled < limit {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        }
    });
    tx
}

struct PhaseRequests {
    deadline: Instant,
    limit: u64,
    next_sequence: AtomicU64,
    pacer: Option<mpsc::Sender<SlotRequest>>,
}

impl PhaseRequests {
    async fn next(&self) -> Option<(u64, Instant)> {
        if let Some(pacer) = &self.pacer {
            let (reply, slot) = oneshot::channel();
            pacer.send(reply).ok()?;
            return slot.await.ok().filter(|_| self.start_time().is_some());
        }
        let now = self.start_time()?;
        let seq = self.next_sequence.fetch_add(1, Ordering::Relaxed);
        (self.limit == 0 || seq < self.limit).then_some((seq, now))
    }

    fn start_time(&self) -> Option<Instant> {
        let now = Instant::now();
        (now < self.deadline).then_some(now)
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
struct ConnectionMetrics<'a> {
    shared: &'a Mutex<Vec<OperationMetrics>>,
    counts: Vec<RequestCounts>,
    samples: Vec<(usize, u64, u64)>,
}

impl ConnectionMetrics<'_> {
    fn record(&mut self, op: usize, slot: Instant, started: Instant, end: Instant) {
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

async fn run_phase(
    args: &Args,
    client: &BenchClient,
    ops: Arc<Vec<Op>>,
    schedule: Arc<Vec<usize>>,
    record: bool,
    duration: Duration,
) -> anyhow::Result<PhaseStats> {
    let metrics = Arc::new(Mutex::new(
        (0..ops.len())
            .map(|_| {
                let histogram = || Histogram::<u64>::new(3).expect("histogram");
                OperationMetrics {
                    counts: RequestCounts::default(),
                    total: histogram(),
                    paced: (args.rate > 0 && record).then(|| (histogram(), histogram())),
                }
            })
            .collect::<Vec<_>>(),
    ));
    let uid_seq = Arc::new(AtomicU64::new(0));
    let uid_count = (args.uid_count > 0).then_some(args.uid_count);
    let secret = HeaderValue::try_from(args.secret.as_str()).ok();
    let start = Instant::now();
    let scheduled = (args.rate > 0).then(|| {
        let count = duration.as_nanos().saturating_mul(args.rate as u128).div_ceil(1_000_000_000);
        count.min(if args.requests > 0 { args.requests as u128 } else { u64::MAX as u128 }) as u64
    });
    let deadline = start + duration;
    let timeout = Duration::from_millis(args.timeout_ms);
    let requests = Arc::new(PhaseRequests {
        deadline,
        limit: args.requests,
        next_sequence: AtomicU64::new(0),
        pacer: scheduled.map(|count| {
            start_pacer(start, deadline, args.rate, count, args.requests, Duration::from_micros(args.pace_spin_us))
        }),
    });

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
            let mut local = ConnectionMetrics {
                shared: &metrics,
                counts: vec![RequestCounts::default(); ops.len()],
                samples: Vec::with_capacity(if record { LATENCY_BATCH_SIZE } else { 0 }),
            };
            while let Some((seq, slot)) = requests.next().await {
                let op_idx = schedule[(seq as usize) % schedule.len()];
                let op = &ops[op_idx];
                let uid_no = uid_count
                    .filter(|_| op.auth)
                    .map(|count| uid_seq.fetch_add(1, Ordering::Relaxed) % count);
                let Some(req) = op.request(&uid_prefix, uid_no, secret.as_ref()) else {
                    local.counts[op_idx].failures.add(Failure::InvalidRequest);
                    break;
                };
                let Some(started) = requests.start_time() else {
                    break;
                };
                let received = tokio::time::timeout(timeout, async {
                    let resp = client.request(req).await.map_err(|_| Failure::Transport)?;
                    Received::read(resp, !op.assertions.is_empty()).await
                }).await.unwrap_or(Err(Failure::Timeout));
                match received.and_then(|reply| reply.verify(&op.assertions).map(|_| reply.body_received_at)) {
                    Ok(end) => {
                        local.counts[op_idx].ok += 1;
                        if record {
                            let begin = if requests.pacer.is_some() { slot } else { started };
                            local.record(op_idx, begin, started, end);
                        }
                    }
                    Err(kind) => local.counts[op_idx].failures.add(kind),
                }
            }
        }));
    }
    for task in tasks {
        task.await?;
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
        .zip(metrics.lock().expect("operation metrics").iter())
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
                dispatch_delay: hist.paced.as_ref().and_then(|(h, _)| Latency::from_histogram(h)),
                request_latency: hist.paced.as_ref().and_then(|(_, h)| Latency::from_histogram(h)),
            }
        })
        .collect();
    let ok = operations.iter().map(|op| op.ok).sum::<u64>();
    Ok(PhaseStats {
        ok,
        failed: operations.iter().map(|op| op.failed).sum(),
        scheduled,
        missed: operations.iter().map(|op| op.missed).sum(),
        elapsed_seconds,
        rps: ok as f64 / elapsed_seconds,
        operations,
    })
}

fn main() -> std::process::ExitCode {
    dtnext_log::cli("dtnext-bench", main_inner)
}
