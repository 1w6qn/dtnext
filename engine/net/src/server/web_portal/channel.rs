use super::super::request::authenticate;
use super::{
    body, etag_response, posts, progress, raw, success, Fault, Gateway, Grant, Grants,
    PlayerResponse, ServerState, Target, API, LOCAL,
};
use hyper::{body::Incoming, Method, Request};
use serde::Deserialize;
use serde_json::json;

pub(super) async fn route(
    g: &Gateway,
    req: Request<Incoming>,
    now: i64,
    state: &ServerState,
) -> Result<PlayerResponse, Fault> {
    let path = req.uri().path().to_owned();
    let method = req.method().clone();
    if let Some(local) = path.strip_prefix(LOCAL) {
        match (&method, local) {
            (&Method::POST, "session") => return session(g, &req, state).await,
            (&Method::POST, "redeem") => return redeem(g, req).await,
            _ => {}
        }
    }
    let uid = g
        .grant(&req, Target::Channel)
        .map(|grant| grant.uid)
        .or_else(|| authenticate(req.headers(), state))
        .ok_or((401, "频道会话已失效"))?;
    let refresh =
        method == Method::GET && (path == format!("{LOCAL}status") || path.starts_with(API));
    let catalog = g.catalog()?.get(refresh).await?;
    if let Some(local) = path.strip_prefix(LOCAL) {
        if method == Method::GET && local == "status" {
            let data = progress(state, &uid, now, None).await?;
            return Ok(success(
                json!({"unreadCount":catalog.unread(&data),"postCount":catalog.posts.len()}),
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
            let query = posts::Query::read(&catalog, req.uri().query().unwrap_or(""))?;
            let data = progress(state, &uid, now, None).await?;
            return query.page(&catalog, &data);
        }
        (&Method::POST, "posts/mark-read") => {
            return posts::mark_read(&catalog, req, state, &uid, now).await;
        }
        _ => {}
    }
    if let Some(key) = route
        .strip_prefix("posts/")
        .and_then(|p| p.strip_suffix("/favorite"))
    {
        return posts::favorite(&catalog, key, method, state, &uid, now).await;
    }
    Err((404, "没有此频道操作"))
}

async fn session(
    g: &Gateway,
    req: &Request<Incoming>,
    state: &ServerState,
) -> Result<PlayerResponse, Fault> {
    g.catalog()?.get(true).await?;
    let uid = g
        .opener_uid(req, state)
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
    Ok(success(json!({"ticket":ticket})))
}

async fn redeem(g: &Gateway, req: Request<Incoming>) -> Result<PlayerResponse, Fault> {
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
    Ok(success(json!({"session":session})))
}
