use super::{
    bearer, body, progress, send_to_shard, success, Fault, Gateway, Grant, Grants, PlayerResponse,
    ServerState, Target, SDK_ROOT,
};
use dtnext_contract::web_portal::{Availability, Open, Opened, Session, State, Ticket};
use dtnext_shard::player_ops::web_portal::{BulletinSeen, GachaHistory, PortalAccount};
use hyper::{body::Incoming, Method, Request};
use serde::Deserialize;
use serde_json::{json, Value};

pub(super) async fn route(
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
        (Method::POST, "/open") => open(g, req, now, state).await,
        (Method::POST, "/redeem") => {
            let args: Ticket = body(req).await?;
            let session = redeem(g, args)?;
            Ok(success(json!(Session { session })))
        }
        (Method::POST, "/close") => close(g, &req),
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
        (Method::POST, "/bulletin/read") => read_bulletin(g, req, now, state).await,
        _ => Err((404, "没有此本地 SDK 接口")),
    }
}

fn opener_uid(g: &Gateway, req: &Request<Incoming>, state: &ServerState) -> Result<String, Fault> {
    g.opener_uid(req, state)
        .ok_or((401, "需要本地 SDK 登录会话"))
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
            catalog.unread(&data)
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

async fn open(
    g: &Gateway,
    req: Request<Incoming>,
    now: i64,
    state: &ServerState,
) -> Result<PlayerResponse, Fault> {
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
    if portal_state(g, state, &uid, args.target, now).await?.status != Availability::Available {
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

fn close(g: &Gateway, req: &Request<Incoming>) -> Result<PlayerResponse, Fault> {
    let session = bearer(req).ok_or((401, "需要 SDK 页面会话"))?;
    let mut grants = g.grants.lock().map_err(|_| (503, "SDK 会话繁忙"))?;
    if grants.sessions.remove(session).is_none() {
        return Err((401, "SDK 页面会话已失效"));
    }
    Ok(success(json!({})))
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

async fn read_bulletin(
    g: &Gateway,
    req: Request<Incoming>,
    now: i64,
    state: &ServerState,
) -> Result<PlayerResponse, Fault> {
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
