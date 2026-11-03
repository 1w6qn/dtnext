use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use clap::Parser;
use hdrhistogram::Histogram;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;

#[derive(Debug, Parser)]
#[command(name = "dtnext-bench", about = "DoctorateNext load generator (M0)")]
struct Args {
    /// target URL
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
    /// request header，形如 "uid: 1"（可重复）
    #[arg(long = "header")]
    headers: Vec<String>,
    /// concurrent connections
    #[arg(long, default_value_t = 32)]
    connections: usize,
    /// duration in seconds
    #[arg(long, default_value_t = 5)]
    duration: u64,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new()).build_http();
    let histogram = Arc::new(Mutex::new(Histogram::<u64>::new(3)?));
    let ok = Arc::new(AtomicU64::new(0));
    let failed = Arc::new(AtomicU64::new(0));
    let start = Instant::now();
    let deadline = start + Duration::from_secs(args.duration);

    let body_bytes = match &args.body_file {
        Some(path) => std::fs::read(path)?,
        None => args.body.clone().unwrap_or_default().into_bytes(),
    };
    let body = Bytes::from(body_bytes);
    let limit = args.requests;
    let issued = Arc::new(AtomicU64::new(0));
    let mut tasks = Vec::with_capacity(args.connections);
    for _ in 0..args.connections {
        let client = client.clone();
        let url = args.url.clone();
        let method = args.method.clone();
        let headers = args.headers.clone();
        let body = body.clone();
        let histogram = Arc::clone(&histogram);
        let ok = Arc::clone(&ok);
        let failed = Arc::clone(&failed);
        let issued = Arc::clone(&issued);
        tasks.push(tokio::spawn(async move {
            while Instant::now() < deadline {
                if limit > 0 && issued.fetch_add(1, Ordering::Relaxed) >= limit {
                    break;
                }
                let started = Instant::now();
                let mut builder = Request::builder().method(method.as_str()).uri(&url);
                for raw in &headers {
                    if let Some((name, value)) = raw.split_once(':') {
                        builder = builder.header(name.trim(), value.trim());
                    }
                }
                let req = match builder.body(Full::new(body.clone())) {
                    Ok(req) => req,
                    Err(_) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                        return;
                    }
                };
                match client.request(req).await {
                    Ok(resp) => {
                        let status = resp.status();
                        let _ = resp.into_body().collect().await;
                        if status.is_success() {
                            ok.fetch_add(1, Ordering::Relaxed);
                            let micros = started.elapsed().as_micros().max(1) as u64;
                            if let Ok(mut hist) = histogram.lock() {
                                let _ = hist.record(micros);
                            }
                        } else {
                            failed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(_) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }));
    }
    for task in tasks {
        let _ = task.await;
    }

    let elapsed = start.elapsed().as_secs_f64().max(0.001);
    let total_ok = ok.load(Ordering::Relaxed);
    let total_failed = failed.load(Ordering::Relaxed);
    println!(
        "ok={} failed={} elapsed={:.3}s rps={:.0}",
        total_ok,
        total_failed,
        elapsed,
        total_ok as f64 / elapsed
    );
    if total_ok > 0 {
        if let Ok(hist) = histogram.lock() {
            println!(
                "latency us: p50={} p90={} p99={} max={}",
                hist.value_at_quantile(0.50),
                hist.value_at_quantile(0.90),
                hist.value_at_quantile(0.99),
                hist.max()
            );
        }
    }
    Ok(())
}
