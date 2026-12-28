use std::sync::Arc;

use bytes::Bytes;
use clap::Parser;
use http_body_util::Full;
use hyper::header::HeaderValue;
use hyper::Request;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use serde::Deserialize;
use serde_json::{json, Value};

mod metrics;
mod pacing;
mod phase;
mod reply;
use phase::run_phase;
use reply::Assertion;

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
    /// 预热和正式测量各自的请求数上限，0 表示各阶段仅按时长截止
    #[arg(long, default_value_t = 0)]
    requests: u64,
    /// request header，形如 "uid: 1"（可重复；单端点模式或无 uid 轮转时使用）
    #[arg(long = "header")]
    headers: Vec<String>,
    /// 并发连接数，必须大于 0
    #[arg(long, default_value_t = 32)]
    connections: usize,
    /// 正式测量秒数，必须大于 0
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
    for item in headers {
        let (name, value) = item.split_once(':')?;
        builder = builder.header(name.trim(), value.trim());
    }
    // 无效请求仍在轮到该操作时按连接计入失败。
    builder.body(Full::new(body)).ok()
}

#[tokio::main]
async fn main_inner() -> anyhow::Result<()> {
    let args = Args::parse();
    anyhow::ensure!(
        args.duration > 0 && args.connections > 0,
        "测量时长和连接数必须大于 0"
    );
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
            args.warmup,
        )
        .await?;
        warm.print_warmup();
        Some(warm)
    } else {
        None
    };
    let stats = run_phase(&args, &client, ops, schedule, true, args.duration).await?;

    stats.print(args.uid_count);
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
            None => Bytes::from(args.body.clone().unwrap_or_default()),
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
    for (idx, req) in spec.requests.into_iter().enumerate() {
        anyhow::ensure!(req.weight > 0, "request weight must be > 0");
        anyhow::ensure!(req.assertions.len() <= 16 && req.assertions.iter().all(Assertion::validate),
            "invalid response assertions for operation {}", req.name);
        let body = if req.body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(serde_json::to_vec(&req.body)?)
        };
        ops.push(Op {
            name: req.name,
            template: request_template(
                &req.method.to_uppercase(),
                &format!("{base}{}", req.path),
                &req.headers,
                body,
            ),
            auth: req.auth,
            assertions: req.assertions,
        });
        schedule.extend(std::iter::repeat_n(idx, req.weight as usize));
    }
    Ok((ops, schedule))
}

fn main() -> std::process::ExitCode {
    dtnext_log::cli("dtnext-bench", main_inner)
}
