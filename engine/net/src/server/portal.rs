use super::request::{read_body, BodyError};
use super::send_to_shard;
use crate::{
    server::bindings::PlayerResponse,
    state::{AuthMode, ServerState},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use bytes::Bytes;
use dtnext_contract::web_portal::{Target, SDK_ROOT};
use dtnext_i18n::Locale;
use dtnext_rules::rhodes_channel::{Change, ChannelProgress};
use dtnext_rules::web_portal::Bulletin;
use dtnext_shard::player_ops::rhodes_channel::ChannelState;
use hyper::{body::Incoming, header, Method, Request, Response};
use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

mod cache;
mod catalog;
mod channel;
mod i18n;
mod posts;
mod sdk;

use cache::CatalogCache;
use catalog::Catalog;

const LOCAL: &str = "/dtnext/communication-channel/";
const API: &str = "/sub-server/communication-channel/api/";
const HTML: &str = include_str!("portal/channel.html");
const PORTAL_HTML: &str = include_str!("portal/index.html");

fn declared(method: &Method, path: &str) -> bool {
    dtnext_contract::WEB_PORTAL_ENDPOINTS
        .iter()
        .any(|(verb, pattern)| {
            if *verb != method.as_str() {
                return false;
            }
            let mut parts = path.split('/');
            pattern.split('/').all(|component| {
                parts.next().is_some_and(|part| {
                    part == component
                        || (matches!(component, "{id}" | "{leaf}")
                            && !part.is_empty()
                            && part.len() <= 160)
                })
            }) && parts.next().is_none()
        })
}

pub(super) fn matches(path: &str) -> bool {
    Target::ALL.iter().any(|t| path == t.page())
        || path.starts_with(LOCAL)
        || path.starts_with(API)
        || path.starts_with(SDK_ROOT)
}

#[derive(Clone)]
struct Grant {
    uid: String,
    target: Target,
    pool_id: Option<String>,
}
#[derive(Default)]
struct Grants {
    tickets: HashMap<String, (Grant, Instant)>,
    sessions: HashMap<String, (Grant, Instant)>,
}

fn fresh() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

impl Grants {
    fn issue(
        map: &mut HashMap<String, (Grant, Instant)>,
        grant: Grant,
        ttl: u64,
    ) -> Option<String> {
        let now = Instant::now();
        map.retain(|_, (_, until)| *until > now);
        if map.len() >= 512 {
            return None;
        }
        let key = fresh();
        map.insert(key.clone(), (grant, now + Duration::from_secs(ttl)));
        Some(key)
    }
    fn redeem(&mut self, ticket: &str, target: Target) -> Option<String> {
        let (grant, until) = self.tickets.get(ticket)?;
        if *until <= Instant::now() || grant.target != target {
            return None;
        }
        let (grant, _) = self.tickets.remove(ticket)?;
        Self::issue(&mut self.sessions, grant, 7200)
    }
    fn holder(&self, session: &str, target: Target) -> Option<Grant> {
        let (grant, until) = self.sessions.get(session)?;
        (*until > Instant::now() && grant.target == target).then(|| grant.clone())
    }
}

pub(crate) struct Gateway {
    catalog: Option<CatalogCache>,
    gacha_supported: bool,
    bulletin: Option<Vec<Bulletin>>,
    grants: Mutex<Grants>,
    opener: Option<String>,
}

impl Gateway {
    pub(crate) fn load(
        dir: Option<&Path>,
        channel_supported: bool,
        gacha_supported: bool,
        bulletin: Option<Vec<Bulletin>>,
    ) -> Self {
        let opener = std::env::var("DTNEXT_CHANNEL_OPENER")
            .ok()
            .filter(|s| s.len() >= 32 && s.len() <= 128 && s.is_ascii());
        let catalog = dir.filter(|_| channel_supported).map(CatalogCache::new);
        Self {
            catalog,
            gacha_supported,
            bulletin,
            grants: Mutex::default(),
            opener,
        }
    }
    fn catalog(&self) -> Result<&CatalogCache, Fault> {
        self.catalog.as_ref().ok_or((503, "当前资源未启用动态频道"))
    }
    fn recognized_opener(&self, req: &Request<Incoming>, mode: AuthMode) -> bool {
        let Some(key) = self.opener.as_deref() else {
            return false;
        };
        mode == AuthMode::Single
            && req
                .headers()
                .get("x-dtnext-web-portal-opener")
                .or_else(|| req.headers().get("x-dtnext-channel-opener"))
                .is_some_and(|v| key.as_bytes().ct_eq(v.as_bytes()).into())
    }
    fn opener_uid(&self, req: &Request<Incoming>, state: &ServerState) -> Option<String> {
        if self.recognized_opener(req, state.auth_mode) {
            Some(state.uid.clone())
        } else {
            super::request::authenticate(req.headers(), state)
        }
    }

    fn grant(&self, req: &Request<Incoming>, target: Target) -> Option<Grant> {
        let token = bearer(req)?;
        self.grants.lock().ok()?.holder(token, target)
    }
}

fn bearer(req: &Request<Incoming>) -> Option<&str> {
    req.headers()
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

fn raw(status: u16, mime: &str, body: impl Into<Bytes>) -> PlayerResponse {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "private, no-store")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header("Cross-Origin-Resource-Policy", "same-origin")
        .header("X-Frame-Options", "DENY")
        .body(body.into())
        .expect("static channel response")
}
fn json_response(status: u16, body: Value) -> PlayerResponse {
    raw(status, "application/json; charset=utf-8", body.to_string())
}
fn success(data: Value) -> PlayerResponse {
    json_response(200, json!({"code":0,"msg":"OK","data":data}))
}
type Fault = (u16, &'static str);
fn failure((status, msg): Fault) -> PlayerResponse {
    json_response(status, json!({"code":status,"msg":msg,"data":null}))
}

fn etag_response(req: &Request<Incoming>, data: Value) -> PlayerResponse {
    use sha2::{Digest, Sha256};
    let bytes = json!({"code":0,"msg":"OK","data":data}).to_string();
    let tag = format!(
        "\"{}\"",
        URL_SAFE_NO_PAD.encode(Sha256::digest(bytes.as_bytes()))
    );
    let fresh = req
        .headers()
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .map(str::trim)
                .any(|s| s == "*" || s == tag || s.strip_prefix("W/") == Some(tag.as_str()))
        });
    let mut resp = if fresh {
        raw(304, "application/json", "")
    } else {
        raw(200, "application/json; charset=utf-8", bytes)
    };
    resp.headers_mut()
        .insert(header::ETAG, tag.parse().expect("encoded ETag"));
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, "private, no-cache".parse().unwrap());
    resp
}

async fn body<T: serde::de::DeserializeOwned>(req: Request<Incoming>) -> Result<T, Fault> {
    if req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(str::trim)
        != Some("application/json")
    {
        return Err((415, "需要 JSON"));
    }
    let bytes = read_body(req.into_body(), 4096, Duration::from_secs(5))
        .await
        .map_err(|error| match error {
            BodyError::Timeout => (408, "请求超时"),
            BodyError::Invalid => (400, "正文过大或无效"),
        })?;
    serde_json::from_slice(&bytes).map_err(|_| (400, "JSON 格式错误"))
}

async fn progress(
    state: &ServerState,
    uid: &str,
    now: i64,
    change: Option<Change>,
) -> Result<ChannelProgress, Fault> {
    match send_to_shard(state, uid, now, ChannelState { change }).await {
        Some(Ok(data)) => Ok(data),
        Some(Err(error)) if error.status == 404 => Err((404, "本地存档尚未同步")),
        _ => Err((503, "本地存档暂不可读写")),
    }
}

fn local_origin(req: &Request<Incoming>, listener: SocketAddr, peer: SocketAddr) -> bool {
    if !listener.ip().is_loopback() || !peer.ip().is_loopback() {
        return false;
    }
    let Some(host) = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
    else {
        return false;
    };
    if host != listener.to_string() && host != format!("localhost:{}", listener.port()) {
        return false;
    }
    if req
        .headers()
        .get("Sec-Fetch-Site")
        .is_some_and(|v| v == "cross-site")
    {
        return false;
    }
    req.headers().get(header::ORIGIN).map_or(true, |v| {
        v.as_bytes() == format!("http://{host}").as_bytes()
    })
}

pub(super) async fn route(
    req: Request<Incoming>,
    listener: SocketAddr,
    peer: SocketAddr,
    now: i64,
    state: &ServerState,
) -> PlayerResponse {
    if !local_origin(&req, listener, peer) {
        return failure((403, "只能从本机频道入口访问"));
    }
    if !declared(req.method(), req.uri().path()) {
        return failure((404, "没有此频道操作"));
    }
    if let Some(target) = Target::ALL
        .into_iter()
        .find(|target| req.uri().path() == target.page())
        .filter(|_| *req.method() == Method::GET)
    {
        let nonce = fresh();
        let cookie = req
            .headers()
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let locale = Locale::from_cookie(cookie);
        let template = if target == Target::Channel {
            HTML
        } else {
            PORTAL_HTML
        };
        let mut res = raw(
            200,
            "text/html; charset=utf-8",
            locale
                .render(template, i18n::english)
                .replace("__LANGUAGE_SCRIPT__", include_str!("portal/language.js"))
                .replace("__CSP_NONCE__", &nonce),
        );
        res.headers_mut().insert(
            header::CONTENT_LANGUAGE,
            header::HeaderValue::from_static(locale.tag()),
        );
        let csp=format!("default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; img-src 'self' blob:; connect-src 'self'; media-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'");
        res.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            csp.parse().expect("static policy and encoded nonce"),
        );
        return res;
    }
    let Some(g) = state.web_portal.as_ref() else {
        return failure((503, "此资源版本未开放频道，或尚未导入频道内容"));
    };
    let response = if req.uri().path().starts_with(SDK_ROOT) {
        sdk::route(g, req, now, state).await
    } else {
        channel::route(g, req, now, state).await
    };
    match response {
        Ok(response) => response,
        Err(error) => failure(error),
    }
}
