mod capture;
mod mail;
mod player;
mod save;
mod stronghold;

use super::console::console;
use super::params::path_segments;
use super::protocol::{read_body, ApiError, Reply};
use super::AdminRequest;
use crate::{auth, Backend};
use bytes::Bytes;
use hyper::body::Incoming;
use std::borrow::Cow;

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) async fn route(&self, path: &str, incoming: Incoming) -> Reply {
        let ctx = &self.state.ctx;
        if !auth::origin_allowed(self.headers, &ctx.cfg.allowed_origins) {
            return Err(ApiError::forbidden_origin());
        }
        if path == "/console" || path.starts_with("/console/") {
            return console(ctx, self.method, self.headers, path);
        }
        let rest = path.strip_prefix("/admin/v1/").ok_or_else(unknown_route)?;
        let segments = path_segments(rest);
        // 大存档走独立上限，先鉴权再读体。普通写请求沿用读体错误优先的顺序。
        match segments.as_slice() {
            [players, uid, action] if players == "players" && action == "import-save" => {
                return self.import_save(uid, incoming).await;
            }
            [players, uid, action, key] if players == "players" && action == "save" => {
                return self.edit_save(uid, key, incoming).await;
            }
            _ => {}
        }
        let body = if auth::is_read(self.method) {
            Bytes::new()
        } else {
            read_body(self.headers, incoming, ctx.cfg.max_body_bytes).await?
        };
        self.dispatch_api(&segments, &body).await
    }

    async fn dispatch_api(&self, segments: &[Cow<'_, str>], body: &[u8]) -> Reply {
        let [resource, path @ ..] = segments else {
            return Err(unknown_route());
        };
        match (resource.as_ref(), path) {
            ("stronghold", path) => self.stronghold(path, body).await,
            ("capture", path) => self.capture(path, body).await,
            ("session", [action]) if action == "ticket" => self.session_ticket(body),
            ("session", [action]) if action == "login" => self.session_login(body),
            ("session", [action]) if action == "logout" => self.session_logout(),
            ("health", []) => self.health(),
            (view @ ("overview" | "metrics" | "shards"), []) => self.shard_stats(view).await,
            ("config", []) => self.config(),
            ("catalog", [module]) => self.catalog(module),
            ("shards", [id]) => self.shard_detail(id).await,
            ("players", []) => self.players().await,
            ("players", [uid]) => self.player_detail(uid).await,
            ("players", [uid, action]) => self.player(uid, action, None, body).await,
            ("players", [uid, action, key]) => self.player(uid, action, Some(key), body).await,
            _ => Err(unknown_route()),
        }
    }
}

pub(super) fn unknown_route() -> ApiError {
    ApiError::not_found("接口不存在")
}
