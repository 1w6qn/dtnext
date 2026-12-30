mod api;
pub(crate) mod host;
mod jobs;
mod live;
mod planning;
mod schedule;
pub(crate) mod store;
mod ui;

use crate::config;
use anyhow::{Context, Result};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    body::Incoming,
    header::{self, HeaderMap},
    server::conn::http1,
    service::service_fn,
    Request, Response,
};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    task::{self, JoinSet},
    time,
};

type Reply = Response<Full<Bytes>>;
struct App {
    port: u16,
    dir: PathBuf,
    store: store::Store,
    auth: Mutex<api::Auth>,
    jobs: Mutex<jobs::Jobs>,
    timer: Mutex<Value>,
    live: live::Live,
    shutdown: AtomicBool,
}

fn content(status: u16, kind: &'static str, data: impl Into<Bytes>) -> Reply {
    Response::builder().status(status).header(header::CONTENT_TYPE,kind)
        .header(header::CACHE_CONTROL,"no-store")
        .header("X-Content-Type-Options","nosniff")
        .header("Referrer-Policy","no-referrer")
        .header("X-Frame-Options","DENY")
        .header("Content-Security-Policy","default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'")
        .body(Full::new(data.into())).unwrap()
}
fn reply(code: u16, v: Value) -> Reply {
    content(code, "application/json; charset=utf-8", v.to_string())
}
fn error(code: u16, message: &str) -> Reply {
    reply(code, json!({"error":message}))
}
fn redirect(path: &'static str) -> Reply {
    let mut response = content(303, "text/plain", "");
    response
        .headers_mut()
        .insert(header::LOCATION, header::HeaderValue::from_static(path));
    response
}
fn header_text<'a>(headers: &'a HeaderMap, key: &str) -> &'a str {
    headers
        .get(key)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
}
fn cookie(headers: &HeaderMap) -> String {
    header_text(headers, "cookie")
        .split(';')
        .find_map(|item| item.trim().strip_prefix("checkin_session="))
        .unwrap_or_default()
        .to_owned()
}

async fn handle(req: Request<Incoming>, app: Arc<App>) -> Reply {
    let (parts, body) = req.into_parts();
    let headers = &parts.headers;
    let host = header_text(headers, "host");
    let origin = header_text(headers, "origin");
    if (host != format!("127.0.0.1:{}", app.port) && host != format!("localhost:{}", app.port))
        || (!origin.is_empty() && origin != format!("http://{host}"))
    {
        return error(403, "仅允许本机控制台访问");
    }
    let path = parts.uri.path().to_owned();
    let post = match parts.method.as_str() {
        "POST" => true,
        "GET" => false,
        _ => return error(405, "不支持的请求方法"),
    };
    if post
        && (header_text(headers, "x-requested-with") != "checkin-webui"
            || !header_text(headers, "content-type").starts_with("application/json"))
    {
        return error(403, "请求来源无法确认");
    }
    let token = cookie(headers);
    let input = if post {
        let Ok(Ok(collected)) = time::timeout(
            Duration::from_secs(15),
            Limited::new(body, 8 * 1024 * 1024).collect(),
        )
        .await
        else {
            return error(413, "请求过大或超时");
        };
        match serde_json::from_slice::<Value>(&collected.to_bytes()) {
            Ok(v) if v.is_object() => v,
            _ => return error(400, "需要 JSON 对象"),
        }
    } else {
        Value::Null
    };
    if app.shutdown.load(Ordering::Acquire) {
        return error(503, "服务正在停止");
    }
    match task::spawn_blocking(move || app.route(&path, post, &token, input)).await {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => {
            let message = format!("{e:#}");
            let status = if [
                "正在执行",
                "运行中",
                "正在运行",
                "已有运行",
                "实时会话已占用",
                "已被占用",
                "数量已达上限",
                "审批已过期",
            ]
            .iter()
            .any(|s| message.contains(s))
            {
                409
            } else {
                400
            };
            error(status, &message)
        }
        Err(_) => error(500, "处理请求时出现错误，请查看运行记录"),
    }
}

async fn listen(app: Arc<App>, host: &host::Host) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", host.port))
        .await
        .with_context(|| format!("无法监听本机端口 {}", host.port))?;
    host.publish()?;
    println!("外部账号自动化控制台 http://127.0.0.1:{}/", host.port);
    let mut connections = JoinSet::new();
    let mut periodic = time::interval(Duration::from_secs(10));
    let mut stop = time::interval(Duration::from_millis(250));
    let signal = tokio::signal::ctrl_c();
    tokio::pin!(signal);
    loop {
        tokio::select! {
            _=&mut signal=>break,
            _=stop.tick()=>if host.stop_path().is_file(){break;},
            _=periodic.tick()=>{
                let service=app.clone();
                match task::spawn_blocking(move||service.tick()).await{
                    Ok(Ok(()))=>{},
                    Ok(Err(e))=>eprintln!("检查定时计划失败，{e:#}"),
                    Err(_)=>eprintln!("本次计划检查中断"),
                }
            }
            result=listener.accept()=>{
                let (socket,_)=result?;
                if connections.len()>=96{continue;}
                let service=app.clone();
                connections.spawn(async move{
                    let http=service_fn(move|req|{
                        let app=service.clone();
                        async move{Ok::<Reply,Infallible>(handle(req,app).await)}
                    });
                    let _=time::timeout(Duration::from_secs(240),http1::Builder::new().keep_alive(false)
                        .serve_connection(TokioIo::new(socket),http)).await;
                });
            }
            Some(_)=connections.join_next()=>{}
        }
    }
    app.shutdown.store(true, Ordering::Release);
    app.jobs.lock().unwrap().cancel_all();
    connections.abort_all();
    while app.jobs.lock().unwrap().count() != 0 {
        time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

pub(crate) fn serve(dir: &Path, port: u16) -> Result<()> {
    fs::create_dir_all(dir)?;
    let _guard = config::lock(&dir.join(host::LOCK), false).context("该数据目录已有控制台实例")?;
    let path = dir.join("timer.json");
    let timer = if path.try_exists()? {
        config::load(&path)?
    } else {
        json!({"dates":{}})
    };
    let app = Arc::new(App {
        dir: dir.to_owned(),
        port,
        store: store::Store::open(dir, true)?,
        auth: Mutex::default(),
        jobs: Mutex::new(jobs::Jobs::open(dir)?),
        timer: Mutex::new(timer),
        live: live::Live::new(dir),
        shutdown: AtomicBool::new(false),
    });
    let host = host::Host::new(dir, port);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let result = runtime.block_on(listen(app, &host));
    drop(runtime);
    host.retire();
    result
}
