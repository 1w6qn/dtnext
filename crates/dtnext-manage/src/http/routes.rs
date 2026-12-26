mod mail;
mod player;
mod save;

use super::access::{
    require_read, require_write, session_login, session_logout, session_ticket, Caller,
};
use super::console::console;
use super::protocol::{decode_path_segment, json_ok, only_get, only_post, read_body, ApiError};
use super::queries::{catalog, config, health, player_detail, players, shard_detail};
use super::stronghold::stronghold;
use super::{backend_call, capture, State};
use crate::auth;
use crate::backend::Backend;
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::HeaderMap;
use hyper::{Method, Response};
use serde_json::json;

type Reply = Result<Response<Full<Bytes>>, ApiError>;

struct AdminRequest<'a, B: Backend> {
    state: &'a State<B>,
    method: &'a Method,
    headers: &'a HeaderMap,
    query: &'a str,
    rid: &'a str,
}

pub(super) async fn route<B: Backend>(
    method: &Method,
    uri: &hyper::Uri,
    headers: HeaderMap,
    incoming: Incoming,
    state: &State<B>,
    rid: &str,
) -> Reply {
    if !auth::origin_allowed(&headers, &state.ctx.cfg.allowed_origins) {
        return Err(ApiError::forbidden_origin());
    }

    let path = uri.path();
    if path == "/console" || path.starts_with("/console/") {
        return console(&state.ctx, method, path);
    }

    let rest = path.strip_prefix("/admin/v1/").ok_or_else(unknown_route)?;
    let segments: Vec<String> = rest
        .split('/')
        .filter(|s| !s.is_empty())
        .map(decode_path_segment)
        .collect();
    let query = uri.query().unwrap_or("");
    let request = AdminRequest {
        state,
        method,
        headers: &headers,
        query,
        rid,
    };

    // 大存档请求先鉴权再读体。其余写请求沿用全局上限，读体错误优先于路由错误。
    match segments.as_slice() {
        [players, uid, action] if players == "players" && action == "import-save" => {
            return request.import_save(uid, incoming).await;
        }
        [players, uid, action, key] if players == "players" && action == "save" => {
            return request.edit_save(uid, key, incoming).await;
        }
        _ => {}
    }

    let body = if request.is_read() {
        Bytes::new()
    } else {
        read_body(&headers, incoming, state.ctx.cfg.max_body_bytes).await?
    };
    let [resource, path @ ..] = segments.as_slice() else {
        return Err(unknown_route());
    };
    match (resource.as_str(), path) {
        ("stronghold", path) => stronghold(state, &headers, method, path, query, &body, rid).await,
        ("capture", path) => capture::route(state, &headers, method, path, query, &body, rid).await,
        ("session", [action]) if action == "ticket" => {
            only_post(method)?;
            session_ticket(state, &headers, &body, rid)
        }
        ("session", [action]) if action == "login" => {
            only_post(method)?;
            session_login(state, &body, rid)
        }
        ("session", [action]) if action == "logout" => {
            only_post(method)?;
            session_logout(state, &headers, rid)
        }
        ("health", []) => {
            only_get(method)?;
            health(state, &headers, rid)
        }
        (view @ ("overview" | "metrics" | "shards"), []) => request.shard_stats(view).await,
        ("config", []) => {
            only_get(method)?;
            config(state, &headers, rid)
        }
        ("catalog", [module]) => {
            only_get(method)?;
            catalog(state, &headers, module, query, rid)
        }
        ("shards", [id]) => {
            only_get(method)?;
            shard_detail(state, &headers, id, rid).await
        }
        ("players", []) => {
            only_get(method)?;
            players(state, &headers, query, rid).await
        }
        ("players", [uid]) => {
            only_get(method)?;
            player_detail(state, &headers, uid, rid).await
        }
        ("players", [uid, action, tail @ ..]) => request.player(uid, action, tail, &body).await,
        _ => Err(unknown_route()),
    }
}

fn unknown_route() -> ApiError {
    ApiError::not_found("接口不存在")
}

impl<B: Backend> AdminRequest<'_, B> {
    fn is_read(&self) -> bool {
        self.method == Method::GET || self.method == Method::HEAD
    }

    fn authorize_read(&self) -> Result<Caller, ApiError> {
        only_get(self.method)?;
        require_read(self.state, self.headers)
    }

    fn authorize_write(&self) -> Result<Caller, ApiError> {
        only_post(self.method)?;
        require_write(self.state, self.headers)
    }

    async fn shard_stats(&self, view: &str) -> Reply {
        self.authorize_read()?;
        let ctx = &self.state.ctx;
        let stats = backend_call(ctx.backend.shard_stats()).await?;
        if view == "shards" {
            return Ok(json_ok(self.rid, json!({ "shards": stats })));
        }
        let players: usize = stats.iter().map(|s| s.players).sum();
        let mut data = json!({
            "uptimeSec": ctx.uptime_secs(),
            "shardCount": stats.len(),
            "players": players,
            "shards": stats,
        });
        if view == "overview" {
            data["version"] = json!(ctx.version);
            data["storeDegraded"] = json!(stats.iter().any(|s| !s.store_ok));
            data["readonly"] = json!(ctx.cfg.readonly);
            data["sessions"] = json!(ctx.sessions.len());
            data["resources"] = json!(ctx.runtime_resources);
            data["apRegeneration"] = json!(ctx.runtime_ap_regeneration);
        }
        Ok(json_ok(self.rid, data))
    }
}
