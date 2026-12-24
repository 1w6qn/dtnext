use super::send_to_shard;
use crate::{
    bindings::PlayerResponse,
    state::{AuthMode, ServerState},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use bytes::Bytes;
use dtnext_rules::rhodes_channel::{Change, ChannelProgress};
use dtnext_shard::player_ops::rhodes_channel::ChannelState;
use http_body_util::{BodyExt, Full, Limited};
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

const PAGE: &str = "/page/communication-channel";
const LOCAL: &str = "/dtnext/communication-channel/";
const API: &str = "/sub-server/communication-channel/api/";
const HTML: &str = include_str!("rhodes_channel.html");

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
    path == PAGE || path.starts_with(LOCAL) || path.starts_with(API)
}

#[derive(Default)]
struct Grants {
    tickets: HashMap<String, (String, Instant)>,
    sessions: HashMap<String, (String, Instant)>,
}

fn fresh() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

impl Grants {
    fn issue(
        map: &mut HashMap<String, (String, Instant)>,
        uid: String,
        ttl: u64,
    ) -> Option<String> {
        let now = Instant::now();
        map.retain(|_, (_, until)| *until > now);
        if map.len() >= 512 {
            return None;
        }
        let key = fresh();
        map.insert(key.clone(), (uid, now + Duration::from_secs(ttl)));
        Some(key)
    }
    fn redeem(&mut self, ticket: &str) -> Option<String> {
        let (uid, until) = self.tickets.remove(ticket)?;
        (until > Instant::now())
            .then(|| Self::issue(&mut self.sessions, uid, 7200))
            .flatten()
    }
    fn holder(&self, session: &str) -> Option<String> {
        let (uid, until) = self.sessions.get(session)?;
        (*until > Instant::now()).then(|| uid.clone())
    }
}

struct CatalogCache {
    root: std::path::PathBuf,
    current: std::sync::RwLock<(std::time::SystemTime, u64, std::sync::Arc<Catalog>)>,
    reload: tokio::sync::Mutex<()>,
}
impl CatalogCache {
    fn stamp(dir: &Path) -> anyhow::Result<(std::time::SystemTime, u64)> {
        let meta = std::fs::metadata(dir.join("manifest.json"))?;
        Ok((meta.modified()?, meta.len()))
    }
    fn load(dir: &Path) -> anyhow::Result<Self> {
        let (time, len) = Self::stamp(dir)?;
        Ok(Self {
            root: dir.to_owned(),
            current: std::sync::RwLock::new((time, len, std::sync::Arc::new(Catalog::load(dir)?))),
            reload: Default::default(),
        })
    }
    fn snapshot(
        &self,
        stamp: Option<(std::time::SystemTime, u64)>,
    ) -> Option<std::sync::Arc<Catalog>> {
        let data = self.current.read().ok()?;
        stamp
            .map_or(true, |s| s == (data.0, data.1))
            .then(|| data.2.clone())
    }
    async fn get(&self, refresh: bool) -> Result<std::sync::Arc<Catalog>, Fault> {
        let unavailable = (503, "本地频道资源不可用，请重新导入");
        if !refresh {
            return self.snapshot(None).ok_or(unavailable);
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
        *self.current.write().map_err(|_| unavailable)? = (stamp.0, stamp.1, catalog.clone());
        Ok(catalog)
    }
}

pub(crate) struct Gateway {
    catalog: CatalogCache,
    grants: Mutex<Grants>,
    opener: Option<String>,
}

impl Gateway {
    pub(crate) fn load(dir: &Path) -> anyhow::Result<Self> {
        let opener = std::env::var("DTNEXT_CHANNEL_OPENER")
            .ok()
            .filter(|s| s.len() >= 32 && s.len() <= 128 && s.is_ascii());
        Ok(Self {
            catalog: CatalogCache::load(dir)?,
            grants: Mutex::default(),
            opener,
        })
    }
    fn recognized_opener(&self, req: &Request<Incoming>, mode: AuthMode) -> bool {
        let Some(key) = self.opener.as_deref() else {
            return false;
        };
        mode == AuthMode::Single
            && req
                .headers()
                .get("x-dtnext-channel-opener")
                .is_some_and(|v| key.as_bytes().ct_eq(v.as_bytes()).into())
    }
    fn uid(&self, req: &Request<Incoming>) -> Option<String> {
        let token = req
            .headers()
            .get(header::AUTHORIZATION)?
            .to_str()
            .ok()?
            .strip_prefix("Bearer ")?;
        self.grants.lock().ok()?.holder(token)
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
        .body(Full::new(body.into()))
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
    let bytes = tokio::time::timeout(
        Duration::from_secs(5),
        Limited::new(req.into_body(), 4096).collect(),
    )
    .await
    .map_err(|_| (408, "请求超时"))?
    .map_err(|_| (400, "正文过大或无效"))?
    .to_bytes();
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
    if req.uri().path() == PAGE && *req.method() == Method::GET {
        let nonce = fresh();
        let mut res = raw(
            200,
            "text/html; charset=utf-8",
            HTML.replace("__CSP_NONCE__", &nonce),
        );
        let csp=format!("default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; img-src 'self' blob:; connect-src 'self'; media-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'");
        res.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            csp.parse().expect("static policy and encoded nonce"),
        );
        return res;
    }
    let Some(g) = state.rhodes_channel.as_ref() else {
        return failure((503, "此资源版本未开放频道，或尚未导入频道内容"));
    };
    match api(g, req, now, state).await {
        Ok(response) => response,
        Err(error) => failure(error),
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
                let uid = if g.recognized_opener(&req, state.auth_mode) {
                    Some(state.uid.clone())
                } else {
                    super::authenticate(&req, state)
                }
                .ok_or((401, "需要当前 DTNext 存档会话"))?;
                let ticket = Grants::issue(
                    &mut g.grants.lock().map_err(|_| (503, "会话不可用"))?.tickets,
                    uid,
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
                    .and_then(|mut grants| grants.redeem(&input.ticket))
                    .ok_or((401, "打开凭据已失效，请从启动器重新打开"))?;
                return Ok(success(json!({"session":session})));
            }
            _ => {}
        }
    }
    let uid = g
        .uid(&req)
        .or_else(|| super::authenticate(&req, state))
        .ok_or((401, "频道会话已失效"))?;
    let refresh =
        method == Method::GET && (path == format!("{LOCAL}status") || path.starts_with(API));
    let catalog = g.catalog.get(refresh).await?;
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
