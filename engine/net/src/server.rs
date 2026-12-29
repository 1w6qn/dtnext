use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;

use dtnext_config::clock::Clock;
use dtnext_shard::{PlayerOperation, ShardError, ShardReply, ShardResult};

use crate::server::bindings::PlayerResponse;
use crate::state::ServerState;

mod account;
mod activities;
pub(crate) mod assist;
pub(crate) mod bindings;
mod building;
pub(crate) mod capture;
mod combat;
mod dispatch;
pub(crate) mod economy;
mod mail;
mod modes;
pub(crate) mod multipart;
mod multiplayer;
pub(crate) mod portal;
mod progression;
mod request;
mod social;

pub(crate) use request::{
    is_account_capture_path, is_appstore_payment_path, GetContext, PostContext,
};

struct HttpService {
    listener: SocketAddr,
    clock: Clock,
    state: Arc<ServerState>,
    assets: Option<Arc<crate::assets::Distribution>>,
    plugins: Option<Arc<crate::assets::PluginDelivery>>,
    client_lua_console: bool,
}

pub async fn serve(
    listener: TcpListener,
    clock: Clock,
    state: Arc<ServerState>,
    assets: Option<Arc<crate::assets::Distribution>>,
    plugins: Option<Arc<crate::assets::PluginDelivery>>,
    client_lua_console: bool,
) -> std::io::Result<()> {
    let http = Arc::new(HttpService {
        listener: listener.local_addr()?,
        clock,
        state,
        assets,
        plugins,
        client_lua_console,
    });
    let mut connections = tokio::task::JoinSet::new();
    loop {
        let (stream, peer) = tokio::select! {
            accepted = crate::gateway::listeners::accept(&listener) => accepted?,
            _ = connections.join_next(), if !connections.is_empty() => continue,
        };
        let io = TokioIo::new(stream);
        let http = Arc::clone(&http);
        connections.spawn(async move {
            let service = service_fn(|req| http.route(req, peer));
            if let Err(err) = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(30))
                .keep_alive(true)
                .serve_connection(io, service)
                .await
            {
                tracing::debug!(%peer, error = %err, "connection closed");
            }
        });
    }
}

impl HttpService {
    async fn route(
        &self,
        req: Request<Incoming>,
        peer: SocketAddr,
    ) -> Result<Response<crate::assets::AssetBody>, Infallible> {
        let response = if portal::matches(req.uri().path()) {
            portal::route(
                req,
                self.listener,
                peer,
                self.clock.server_time_seconds(),
                &self.state,
            )
            .await
        } else if req.uri().path() == "/dtnext/client-lua-console/v1" {
            self.console_capability(req.method(), peer)
        } else {
            if let Some(plugins) = &self.plugins {
                if let Some(response) =
                    crate::assets::PluginDelivery::route(Arc::clone(plugins), &req).await
                {
                    return Ok(response);
                }
            }
            if let Some(assets) = &self.assets {
                if let Some(response) = assets.route(&req).await {
                    return Ok(response);
                }
            }
            request::handle(req, self.clock, &self.state).await
        };
        Ok(response.map(crate::assets::full))
    }

    fn console_capability(&self, method: &Method, peer: SocketAddr) -> PlayerResponse {
        let allowed = self.listener.ip() == std::net::Ipv4Addr::LOCALHOST
            && self.client_lua_console
            && peer.ip().is_loopback()
            && method == Method::HEAD;
        let builder = Response::builder().header(http::header::CACHE_CONTROL, "no-store");
        let builder = if allowed {
            builder.status(204).header("X-DTNext-Lua-Console", "1")
        } else {
            builder.status(404)
        };
        builder
            .body(Bytes::new())
            .expect("client console capability response")
    }
}

pub(crate) fn bad_request() -> PlayerResponse {
    error_response(dtnext_contract::errors::BAD_REQUEST)
}

pub(crate) async fn send_to_shard<C: PlayerOperation>(
    state: &ServerState,
    uid: &str,
    now: i64,
    operation: C,
) -> Option<ShardResult<C::Output>> {
    state
        .router
        .handle_for(uid)
        .execute(uid, now, operation)
        .await
        .ok()
}

fn error_response(def: dtnext_contract::errors::ErrorDef) -> PlayerResponse {
    json_status(
        StatusCode::from_u16(def.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        def.body,
    )
}

pub(crate) fn service_unavailable() -> PlayerResponse {
    error_response(dtnext_contract::errors::SHARD_UNAVAILABLE)
}

fn unauthorized() -> PlayerResponse {
    error_response(dtnext_contract::errors::MISSING_SECRET)
}

fn shard_error(error: ShardError) -> PlayerResponse {
    json_status(
        StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        error.body,
    )
}

fn shard_output<T>(result: Option<ShardResult<T>>) -> Result<T, PlayerResponse> {
    result.ok_or_else(service_unavailable)?.map_err(shard_error)
}

async fn query_shard<C: PlayerOperation>(
    state: &ServerState,
    uid: &str,
    now: i64,
    command: C,
) -> Result<C::Output, PlayerResponse> {
    shard_output(send_to_shard(state, uid, now, command).await)
}

fn player_reply(reply: ShardReply, status: u16) -> PlayerResponse {
    let Ok(status) = StatusCode::from_u16(status) else {
        return service_unavailable();
    };
    let mut response = json_status(status, reply.bytes);
    if reply.gzip {
        response.headers_mut().insert(
            hyper::header::CONTENT_ENCODING,
            hyper::header::HeaderValue::from_static("gzip"),
        );
    }
    response
}

pub(crate) fn shard_reply(result: Option<ShardResult>, status: u16) -> PlayerResponse {
    match shard_output(result) {
        Ok(reply) => player_reply(reply, status),
        Err(response) => response,
    }
}

fn json_value(value: serde_json::Value) -> PlayerResponse {
    json_ok(value.to_string())
}

fn json_ok(body: impl Into<Bytes>) -> PlayerResponse {
    json_status(StatusCode::OK, body)
}

pub(crate) fn json_status(status: StatusCode, body: impl Into<Bytes>) -> PlayerResponse {
    Response::builder()
        .status(status)
        .header(
            hyper::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
        .body(body.into())
        .expect("valid response")
}

pub(crate) fn not_found(method: &Method, path: &str) -> PlayerResponse {
    let text = format!("Cannot {} {}", method, path);
    let body = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Error</title>\n</head>\n<body>\n<pre>{}</pre>\n</body>\n</html>\n",
        text
    );
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(hyper::header::CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Bytes::from(body))
        .expect("valid response")
}
