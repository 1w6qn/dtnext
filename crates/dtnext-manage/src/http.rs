mod access;
mod capture;
mod commands;
mod console;
mod gold;
mod params;
mod protocol;
mod queries;
mod routes;
mod stronghold;

use crate::backend::{Backend, BackendError};
use crate::token::rand_hex;
use crate::ManageContext;
use access::Tickets;
use bytes::Bytes;
use gold::GoldGrants;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::{TokioIo, TokioTimer};
use params::Query;
use protocol::{with_security, ApiError, Reply};
use std::convert::Infallible;
use std::future::Future;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

const BACKEND_TIMEOUT: Duration = Duration::from_secs(2);

struct State<B: Backend> {
    ctx: ManageContext<B>,
    tickets: Tickets,
    gold_grants: GoldGrants,
    lua_console_ports: Option<(u16, u16)>,
    local_listener: bool,
}

struct AdminRequest<'a, B: Backend> {
    state: &'a State<B>,
    method: &'a hyper::Method,
    headers: &'a hyper::HeaderMap,
    query: Query<'a>,
    rid: &'a str,
}

impl<B: Backend> AdminRequest<'_, B> {
    fn ok(&self, data: impl serde::Serialize) -> Reply {
        protocol::json_ok(self.rid, data)
    }
}

pub async fn serve<B: Backend + 'static>(
    addr: String,
    ctx: ManageContext<B>,
    shutdown: tokio::sync::oneshot::Receiver<()>,
) -> std::io::Result<()> {
    let listener = TcpListener::bind(&addr).await?;
    tracing::info!(addr = %addr, readonly = ctx.cfg.readonly, "admin plane listening");
    let address = listener.local_addr()?;
    let lua_console_ports = ctx
        .lua_console_game_port
        .filter(|_| !ctx.cfg.readonly && address.ip() == std::net::Ipv4Addr::LOCALHOST)
        .map(|port| (port, address.port()));
    let state = Rc::new(State {
        ctx,
        tickets: Tickets::default(),
        gold_grants: GoldGrants::default(),
        lua_console_ports,
        local_listener: address.ip().is_loopback(),
    });
    // Backend 的异步方法不保证 Send，连接任务须留在管理面线程。
    let local = tokio::task::LocalSet::new();
    local
        .run_until(async move {
            tokio::select! {
                res = accept_loop(listener, state) => res,
                _ = shutdown => {
                    tracing::info!("admin plane shutting down");
                    Ok(())
                }
            }
        })
        .await
}

async fn accept_loop<B: Backend + 'static>(
    listener: TcpListener,
    state: Rc<State<B>>,
) -> std::io::Result<()> {
    use std::io::ErrorKind::{ConnectionAborted, ConnectionReset, Interrupted};

    loop {
        let (stream, peer) = match listener.accept().await {
            Err(err)
                if matches!(
                    err.kind(),
                    ConnectionAborted | ConnectionReset | Interrupted
                ) =>
            {
                tokio::task::yield_now().await;
                continue;
            }
            result => result?,
        };
        let io = TokioIo::new(stream);
        let state = Rc::clone(&state);
        tokio::task::spawn_local(async move {
            let service = service_fn(|req| dispatch(req, &state));
            if let Err(err) = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(30))
                .keep_alive(true)
                .serve_connection(io, service)
                .await
            {
                tracing::debug!(%peer, error = %err, "admin connection closed");
            }
        });
    }
}

async fn dispatch<B: Backend>(
    req: Request<Incoming>,
    state: &State<B>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let started = Instant::now();
    let (parts, incoming) = req.into_parts();
    let path = parts.uri.path();
    let rid = rand_hex::<8>();
    let request = AdminRequest {
        state,
        method: &parts.method,
        headers: &parts.headers,
        query: Query::new(parts.uri.query().unwrap_or_default()),
        rid: &rid,
    };
    let resp = request
        .route(path, incoming)
        .await
        .unwrap_or_else(|err| err.into_response(&rid));
    // 静态资源允许短缓存，API 一律 no-store（管理面数据不可缓存）。
    let cache = if resp.status().is_success() && path.starts_with("/console/static/") {
        "public, max-age=60"
    } else {
        "no-store"
    };
    let resp = with_security(resp, cache);
    tracing::debug!(
        method = %parts.method,
        path = %path,
        status = resp.status().as_u16(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "admin request"
    );
    Ok(resp)
}

async fn timed<F, T>(fut: F) -> Result<T, ApiError>
where
    F: Future<Output = T>,
{
    match tokio::time::timeout(BACKEND_TIMEOUT, fut).await {
        Ok(value) => Ok(value),
        Err(_) => {
            tracing::warn!("admin backend call timed out");
            Err(ApiError::timeout())
        }
    }
}

async fn backend_call<F, T>(fut: F) -> Result<T, ApiError>
where
    F: Future<Output = Result<T, BackendError>>,
{
    timed(fut).await?.map_err(|err| {
        tracing::warn!(error = %err, "admin backend error");
        ApiError::shard_unavailable()
    })
}
