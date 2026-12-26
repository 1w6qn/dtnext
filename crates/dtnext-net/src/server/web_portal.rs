use super::send_to_shard;
use crate::{
    bindings::PlayerResponse,
    state::{AuthMode, ServerState},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use bytes::Bytes;
use dtnext_contract::web_portal::{
    Availability, Open, Opened, Session, State, Target, Ticket, SDK_ROOT,
};
use dtnext_rules::rhodes_channel::{Change, ChannelProgress};
use dtnext_rules::web_portal::Bulletin;
use dtnext_shard::player_ops::rhodes_channel::ChannelState;
use dtnext_shard::player_ops::web_portal::{BulletinSeen, GachaHistory, PortalAccount};
use super::request::{BodyError, read_body};
use hyper::{body::Incoming, header, Method, Request, Response};
use rand::{rngs::OsRng, RngCore};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

mod catalog;
use catalog::Catalog;

const LOCAL: &str = "/dtnext/communication-channel/";
const API: &str = "/sub-server/communication-channel/api/";
const HTML: &str = include_str!("rhodes_channel.html");
const PORTAL_HTML: &str = include_str!("web_portal.html");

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

struct CatalogCache {
    root: std::path::PathBuf,
    current: std::sync::RwLock<Option<(std::time::SystemTime, u64, std::sync::Arc<Catalog>)>>,
    reload: tokio::sync::Mutex<()>,
}
impl CatalogCache {
    fn stamp(dir: &Path) -> anyhow::Result<(std::time::SystemTime, u64)> {
        let meta = std::fs::metadata(dir.join("manifest.json"))?;
        Ok((meta.modified()?, meta.len()))
    }
    fn new(dir: &Path) -> Self {
        Self {
            root: dir.to_owned(),
            current: Default::default(),
            reload: Default::default(),
        }
    }
    fn snapshot(
        &self,
        stamp: Option<(std::time::SystemTime, u64)>,
    ) -> Option<std::sync::Arc<Catalog>> {
        let guard = self.current.read().ok()?;
        let data = guard.as_ref()?;
        stamp
            .map_or(true, |s| s == (data.0, data.1))
            .then(|| data.2.clone())
    }
    async fn get(&self, refresh: bool) -> Result<std::sync::Arc<Catalog>, Fault> {
        let unavailable = (503, "本地频道资源不可用，请重新导入");
        if !refresh {
            if let Some(data) = self.snapshot(None) {
                return Ok(data);
            }
        }
        let stamp = Self::stamp(&self.root).map_err(|_| unavailable)?;
        if let Some(cached) = self.snapshot(Some(stamp)) {
            return Ok(cached);
        }
        let _update = self.reload.lock().await;
        let stamp = Self::stamp(&self.root).map_err(|_| unavailable)?;
        if let Some(cached) = self.snapshot(Some(stamp)) {
            return Ok(cached);
        }
        let root = self.root.clone();
        let catalog = std::sync::Arc::new(
            tokio::task::spawn_blocking(move || Catalog::load(&root))
                .await
                .map_err(|_| unavailable)?
                .map_err(|_| unavailable)?,
        );
        *self.current.write().map_err(|_| unavailable)? = Some((stamp.0, stamp.1, catalog.clone()));
        Ok(catalog)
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
    fn grant(&self, req: &Request<Incoming>, target: Target) -> Option<Grant> {
        let token = req
            .headers()
            .get(header::AUTHORIZATION)?
            .to_str()
            .ok()?
            .strip_prefix("Bearer ")?;
        self.grants.lock().ok()?.holder(token, target)
    }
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
        let mut res = raw(
            200,
            "text/html; charset=utf-8",
            (if target == Target::Channel {
                HTML
            } else {
                PORTAL_HTML
            })
            .replace("__CSP_NONCE__", &nonce),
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
        sdk(g, req, now, state).await
    } else {
        api(g, req, now, state).await
    };
    match response {
        Ok(response) => response,
        Err(error) => failure(error),
    }
}

fn opener_uid(g: &Gateway, req: &Request<Incoming>, state: &ServerState) -> Result<String, Fault> {
    if g.recognized_opener(req, state.auth_mode) {
        Ok(state.uid.clone())
    } else {
        super::request::authenticate(req.headers(), state).ok_or((401, "需要本地 SDK 登录会话"))
    }
}
async fn history(state: &ServerState, uid: &str, now: i64) -> Result<Vec<Value>, Fault> {
    match send_to_shard(state, uid, now, GachaHistory {}).await {
        Some(Ok(rows)) => Ok(rows),
        Some(Err(error)) if error.status == 404 => Err((404, "本地存档尚未同步")),
        _ => Err((503, "本地寻访记录暂不可读")),
    }
}
async fn seen(
    state: &ServerState,
    uid: &str,
    now: i64,
    read: Vec<String>,
) -> Result<std::collections::BTreeSet<String>, Fault> {
    match send_to_shard(state, uid, now, BulletinSeen { read }).await {
        Some(Ok(rows)) => Ok(rows),
        Some(Err(error)) if error.status == 404 => Err((404, "本地存档尚未同步")),
        _ => Err((503, "本地公告状态暂不可读")),
    }
}
async fn portal_state(
    g: &Gateway,
    state: &ServerState,
    uid: &str,
    target: Target,
    now: i64,
) -> Result<State, Fault> {
    let unread = match target {
        Target::Channel => {
            let Some(cache) = g.catalog.as_ref() else {
                return Ok(State::for_target(target, None));
            };
            let catalog = cache.get(true).await?;
            let data = progress(state, uid, now, None).await?;
            catalog
                .posts
                .iter()
                .filter_map(|p| p["id"].as_str())
                .filter(|id| !data.seen.contains(*id))
                .count()
        }
        Target::GachaLog if g.gacha_supported => {
            match send_to_shard(state, uid, now, PortalAccount {}).await {
                Some(Ok(true)) => 0,
                Some(Ok(false)) => return Ok(State::for_target(target, None)),
                _ => return Err((503, "本地存档暂不可读")),
            }
        }
        Target::Bulletin => {
            let Some(rows) = g.bulletin.as_ref() else {
                return Ok(State::for_target(target, None));
            };
            let flags = seen(state, uid, now, Vec::new()).await?;
            rows.iter()
                .filter(|row| row.active(now) && !flags.contains(&row.id))
                .count()
        }
        _ => return Ok(State::for_target(target, None)),
    };
    Ok(State::for_target(target, Some(unread)))
}
fn issue(g: &Gateway, grant: Grant) -> Result<String, Fault> {
    Grants::issue(
        &mut g.grants.lock().map_err(|_| (503, "SDK 会话繁忙"))?.tickets,
        grant,
        60,
    )
    .ok_or((429, "打开次数过多"))
}
fn redeem(g: &Gateway, ticket: Ticket) -> Result<String, Fault> {
    g.grants
        .lock()
        .map_err(|_| (503, "SDK 会话繁忙"))?
        .redeem(&ticket.ticket, ticket.target)
        .ok_or((401, "票据无效或不属于此页面"))
}
fn authorized_grant(g: &Gateway, req: &Request<Incoming>, target: Target) -> Result<Grant, Fault> {
    g.grant(req, target)
        .ok_or((401, "SDK 页面会话失效或业务不匹配"))
}
async fn sdk(
    g: &Gateway,
    req: Request<Incoming>,
    now: i64,
    state: &ServerState,
) -> Result<PlayerResponse, Fault> {
    let path = req
        .uri()
        .path()
        .strip_prefix(SDK_ROOT)
        .unwrap_or_default()
        .to_owned();
    let method = req.method().clone();
    if req.uri().query().is_some() {
        return Err((400, "SDK 查询参数无效"));
    }
    match (method, path.as_str()) {
        (Method::GET, "/state") => {
            let uid = opener_uid(g, &req, state)?;
            let mut states = Vec::new();
            for target in Target::ALL {
                states.push(match portal_state(g, state, &uid, target, now).await {
                    Ok(value) => value,
                    Err((404 | 503, _)) => State::for_target(target, None),
                    Err(error) => return Err(error),
                });
            }
            Ok(success(json!({"portals":states})))
        }
        (Method::POST, "/open") => {
            let uid = opener_uid(g, &req, state)?;
            let args: Open = body(req).await?;
            if args.pool_id.as_ref().is_some_and(|id| {
                args.target != Target::GachaLog
                    || id.is_empty()
                    || id.len() > 128
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            }) {
                return Err((400, "寻访记录参数无效"));
            }
            if portal_state(g, state, &uid, args.target, now).await?.status
                != Availability::Available
            {
                return Err((503, "本地网页业务未启用"));
            }
            let ticket = issue(
                g,
                Grant {
                    uid,
                    target: args.target,
                    pool_id: args.pool_id,
                },
            )?;
            Ok(success(json!(Opened {
                target: args.target,
                page: args.target.page().to_owned(),
                ticket
            })))
        }
        (Method::POST, "/redeem") => {
            let args: Ticket = body(req).await?;
            let session = redeem(g, args)?;
            Ok(success(json!(Session { session })))
        }
        (Method::POST, "/close") => {
            let session = req
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .ok_or((401, "需要 SDK 页面会话"))?
                .to_owned();
            let mut grants = g.grants.lock().map_err(|_| (503, "SDK 会话繁忙"))?;
            if grants.sessions.remove(&session).is_none() {
                return Err((401, "SDK 页面会话已失效"));
            }
            Ok(success(json!({})))
        }
        (Method::GET, "/gacha-log") => {
            let grant = authorized_grant(g, &req, Target::GachaLog)?;
            if !g.gacha_supported {
                return Err((503, "当前资源未启用寻访记录"));
            }
            let mut rows = history(state, &grant.uid, now).await?;
            if let Some(pool) = grant.pool_id.as_ref() {
                rows.retain(|row| row["poolId"].as_str() == Some(pool.as_str()));
            }
            rows.reverse();
            Ok(success(json!({"records":rows,"pool_id":grant.pool_id})))
        }
        (Method::GET, "/bulletin") => {
            let grant = authorized_grant(g, &req, Target::Bulletin)?;
            let rows = g.bulletin.as_ref().ok_or((503, "当前资源缺少活动公告"))?;
            let flags = seen(state, &grant.uid, now, Vec::new()).await?;
            let items: Vec<_> = rows
                .iter()
                .filter(|row| row.active(now))
                .map(|row| json!({"notice":row,"isNew":!flags.contains(&row.id)}))
                .collect();
            Ok(success(json!({"items":items,"serverTime":now})))
        }
        (Method::POST, "/bulletin/read") => {
            let grant = authorized_grant(g, &req, Target::Bulletin)?;
            let rows = g.bulletin.as_ref().ok_or((503, "当前资源缺少活动公告"))?;
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Read {
                ids: Vec<String>,
            }
            let input: Read = body(req).await?;
            if input.ids.is_empty()
                || input.ids.len() > 100
                || input
                    .ids
                    .iter()
                    .any(|id| !rows.iter().any(|row| row.active(now) && row.id == *id))
            {
                return Err((400, "活动公告已变化，请刷新"));
            }
            let flags = seen(state, &grant.uid, now, input.ids).await?;
            Ok(success(
                json!({"redDotCount":rows.iter().filter(|row| row.active(now) && !flags.contains(&row.id)).count()}),
            ))
        }
        _ => Err((404, "没有此本地 SDK 接口")),
    }
}

async fn api(
    g: &Gateway,
    req: Request<Incoming>,
    now: i64,
    state: &ServerState,
) -> Result<PlayerResponse, Fault> {
    let path = req.uri().path().to_owned();
    let method = req.method().clone();
    if let Some(local) = path.strip_prefix(LOCAL) {
        match (method.clone(), local) {
            (Method::POST, "session") => {
                g.catalog()?.get(true).await?;
                let uid = if g.recognized_opener(&req, state.auth_mode) {
                    Some(state.uid.clone())
                } else {
                    super::request::authenticate(req.headers(), state)
                }
                .ok_or((401, "需要当前 DTNext 存档会话"))?;
                let ticket = Grants::issue(
                    &mut g.grants.lock().map_err(|_| (503, "会话不可用"))?.tickets,
                    Grant {
                        uid,
                        target: Target::Channel,
                        pool_id: None,
                    },
                    60,
                )
                .ok_or((429, "打开的窗口太多"))?;
                return Ok(success(json!({"ticket":ticket})));
            }
            (Method::POST, "redeem") => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Redeem {
                    ticket: String,
                }
                let input: Redeem = body(req).await?;
                let session = g
                    .grants
                    .lock()
                    .ok()
                    .and_then(|mut grants| grants.redeem(&input.ticket, Target::Channel))
                    .ok_or((401, "打开凭据已失效，请从启动器重新打开"))?;
                return Ok(success(json!({"session":session})));
            }
            _ => {}
        }
    }
    let uid = g
        .grant(&req, Target::Channel)
        .map(|grant| grant.uid)
        .or_else(|| super::request::authenticate(req.headers(), state))
        .ok_or((401, "频道会话已失效"))?;
    let refresh =
        method == Method::GET && (path == format!("{LOCAL}status") || path.starts_with(API));
    let catalog = g.catalog()?.get(refresh).await?;
    fn id(post: &Value) -> Option<&str> {
        post.get("id").and_then(Value::as_str)
    }
    if let Some(local) = path.strip_prefix(LOCAL) {
        if method == Method::GET && local == "status" {
            let data = progress(state, &uid, now, None).await?;
            return Ok(success(
                json!({"unreadCount":catalog.posts.iter().filter_map(id).filter(|k|!data.seen.contains(*k)).count(),"postCount":catalog.posts.len()}),
            ));
        }
        if let Some(leaf) = local
            .strip_prefix("media/")
            .filter(|_| method == Method::GET)
        {
            let (mime, bytes) = catalog.media(leaf).ok_or((404, "本地没有此图片"))?;
            return Ok(raw(200, mime, bytes));
        }
        return Err((404, "没有此频道操作"));
    }
    let route = path.strip_prefix(API).ok_or((404, "没有此频道操作"))?;
    match (&method, route) {
        (&Method::GET, "categories") => {
            return Ok(etag_response(
                &req,
                json!({"categories":catalog.categories}),
            ))
        }
        (&Method::GET, "emojis") => {
            return Ok(etag_response(&req, json!({"emojis":catalog.emojis})))
        }
        (&Method::GET, "posts") => {
            let mut category = None;
            let mut cursor = None;
            let mut limit = None;
            for (k, v) in url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()) {
                match k.as_ref() {
                    "category" if category.is_none() => category = Some(v.into_owned()),
                    "cursor" if cursor.is_none() => cursor = Some(v.into_owned()),
                    "limit" if limit.is_none() => {
                        limit = Some(
                            v.parse::<usize>()
                                .ok()
                                .filter(|n| (1..=100).contains(n))
                                .ok_or((400, "页大小无效"))?,
                        )
                    }
                    _ => return Err((400, "查询条件无效")),
                }
            }
            let category = category.as_deref().unwrap_or("all");
            let num = category.parse::<i64>().ok().filter(|n| {
                *n > 0
                    && catalog
                        .categories
                        .iter()
                        .any(|c| c["id"].as_i64() == Some(*n))
            });
            if !matches!(category, "favorites" | "all") && num.is_none() {
                return Err((400, "分类不存在"));
            }
            let data = progress(state, &uid, now, None).await?;
            let posts = &catalog.posts;
            let unread = posts
                .iter()
                .filter_map(id)
                .filter(|key| !data.seen.contains(*key))
                .count();
            let eligible = |p: &&Value| match category {
                "all" => true,
                "favorites" => id(p).is_some_and(|key| data.favorites.contains(key)),
                _ => p["categories"].as_array().is_some_and(|ids| {
                    ids.iter()
                        .any(|n| n.as_i64() == num || n.as_str() == Some(category))
                }),
            };
            let start = match cursor.as_deref().filter(|s| !s.is_empty()) {
                Some(key) => {
                    posts
                        .iter()
                        .position(|p| id(p) == Some(key))
                        .ok_or((400, "翻页位置不存在"))?
                        + 1
                }
                None => 0,
            };
            let n = limit.unwrap_or(20);
            let mut filtered = posts[start..].iter().filter(eligible);
            let mut page = Vec::new();
            for post in filtered.by_ref().take(n) {
                let key = id(post).expect("validated post");
                let mut post = post.clone();
                post["isNew"] = json!(!data.seen.contains(key));
                post["isFavorited"] = json!(data.favorites.contains(key));
                post["likedBy"] = json!([]);
                page.push(post);
            }
            let more = filtered.next().is_some();
            let next = if more { page.last().and_then(id) } else { None };
            return Ok(success(
                json!({"posts":page,"nextCursor":next,"hasMore":more,"unreadCount":unread}),
            ));
        }
        (&Method::POST, "posts/mark-read") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct Read {
                last_seen_id: String,
            }
            let read: Read = body(req).await?;
            let at = catalog
                .posts
                .iter()
                .position(|p| id(p) == Some(read.last_seen_id.as_str()))
                .ok_or((404, "动态不存在"))?;
            let published = catalog.posts[at..]
                .iter()
                .filter_map(id)
                .map(str::to_owned)
                .collect();
            let data = progress(state, &uid, now, Some(Change::Read { published })).await?;
            return Ok(success(
                json!({"unreadCount":catalog.posts.iter().filter_map(id).filter(|k|!data.seen.contains(*k)).count()}),
            ));
        }
        _ => {}
    }
    if let Some(key) = route
        .strip_prefix("posts/")
        .and_then(|p| p.strip_suffix("/favorite"))
    {
        if method != Method::POST && method != Method::DELETE {
            return Err((405, "此操作方法不适用"));
        }
        if !catalog.posts.iter().any(|p| id(p) == Some(key)) {
            return Err((404, "动态不存在"));
        }
        let data = progress(
            state,
            &uid,
            now,
            Some(Change::Favorite {
                id: key.to_owned(),
                enabled: method == Method::POST,
            }),
        )
        .await?;
        return Ok(success(
            json!({"id":key,"favorited":data.favorites.contains(key)}),
        ));
    }
    Err((404, "没有此频道操作"))
}
