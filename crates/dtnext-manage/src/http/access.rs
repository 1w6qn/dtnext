use super::protocol::{json_field, json_ok, ApiError};
use super::State;
use crate::auth;
use crate::backend::Backend;
use crate::session::{Role, Session};
use crate::token::rand_hex;
use bytes::Bytes;
use http_body_util::Full;
use hyper::header::{HeaderMap, HeaderValue, SET_COOKIE};
use hyper::{Response, StatusCode};
use serde_json::json;
use std::time::{Duration, Instant};

const TICKET_TTL: Duration = Duration::from_secs(60);
const COOKIE_NAME: &str = "dn_admin";

pub(super) fn session_ticket<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    body: &Bytes,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let token = auth::bearer(headers).or_else(|| json_field(body, "token"));
    let Some(token) = token else {
        return Err(ApiError::invalid_param("缺少 token 字段"));
    };
    if !state.ctx.token.verify(&token) {
        tracing::warn!(
            fingerprint = %state.ctx.token.fingerprint(),
            "admin auth failed: ticket token mismatch"
        );
        return Err(ApiError::unauthorized());
    }
    let ticket = rand_hex::<24>();
    {
        let now = Instant::now();
        let mut tickets = state.tickets.lock().expect("ticket table poisoned");
        tickets.retain(|_, created| now.duration_since(*created) <= TICKET_TTL);
        tickets.insert(ticket.clone(), now);
    }
    Ok(json_ok(
        rid,
        json!({ "ticket": ticket, "expiresIn": TICKET_TTL.as_secs() }),
    ))
}

pub(super) fn session_login<B: Backend>(
    state: &State<B>,
    body: &Bytes,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let Some(ticket) = json_field(body, "ticket") else {
        return Err(ApiError::invalid_param("缺少 ticket 字段"));
    };
    // 一次性：取出即作废，即使已过期也不回填。
    let valid = {
        let now = Instant::now();
        let mut tickets = state.tickets.lock().expect("ticket table poisoned");
        match tickets.remove(&ticket) {
            Some(created) => now.duration_since(created) <= TICKET_TTL,
            None => false,
        }
    };
    if !valid {
        tracing::warn!(
            fingerprint = %state.ctx.token.fingerprint(),
            "admin login failed: invalid ticket"
        );
        return Err(ApiError::unauthorized());
    }
    let ttl = session_ttl(&state.ctx.cfg);
    let (sid, csrf) = state.ctx.sessions.insert(Role::Operator, ttl);
    let mut resp = json_ok(
        rid,
        json!({
            "csrf": csrf,
            "role": "operator",
            "expiresIn": ttl.as_secs(),
        }),
    );
    resp.headers_mut()
        .append(SET_COOKIE, cookie_header(&sid, ttl.as_secs()));
    Ok(resp)
}

pub(super) fn session_logout<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    // 登出属于鉴权流程：readonly 模式下依然允许（否则默认只读时控制台无法退出）。
    let caller = require_read(state, headers)?;
    verify_csrf(&caller, headers)?;
    if let Caller::Cookie { sid, .. } = &caller {
        state.ctx.sessions.remove(sid);
    }
    let mut resp = json_ok(rid, json!({ "loggedOut": true }));
    resp.headers_mut().append(SET_COOKIE, cookie_header("", 0));
    Ok(resp)
}

pub(super) enum Caller {
    Bearer,
    Cookie { sid: String, session: Session },
}

impl Caller {
    pub(super) fn is_operator(&self) -> bool {
        match self {
            Self::Bearer => true,
            Self::Cookie { session, .. } => session.role == Role::Operator,
        }
    }
}

pub(super) fn authenticate<B: Backend>(state: &State<B>, headers: &HeaderMap) -> Option<Caller> {
    if let Some(token) = auth::bearer(headers) {
        if state.ctx.token.verify(&token) {
            return Some(Caller::Bearer);
        }
        tracing::warn!(
            fingerprint = %state.ctx.token.fingerprint(),
            "admin auth failed: bearer token mismatch"
        );
    }
    let sid = auth::cookie(headers, COOKIE_NAME)?;
    let session = state.ctx.sessions.get(&sid, session_ttl(&state.ctx.cfg))?;
    Some(Caller::Cookie { sid, session })
}

pub(super) fn require_read<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
) -> Result<Caller, ApiError> {
    authenticate(state, headers).ok_or_else(ApiError::unauthorized)
}

/// 会话写入必须带 \`X-CSRF-Token\`；Bearer 视为受信客户端（无浏览器 CSRF 面）。
pub(super) fn verify_csrf(caller: &Caller, headers: &HeaderMap) -> Result<(), ApiError> {
    let Caller::Cookie { session, .. } = caller else {
        return Ok(());
    };
    let given = headers
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if given == session.csrf {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "ADMIN_FORBIDDEN_CSRF",
            "CSRF 校验失败",
        ))
    }
}

/// 玩家写端点守卫：readonly 一律 403（即使 Bearer）；
/// 否则 Bearer 放行，Cookie 会话需 CSRF。
pub(super) fn require_write<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
) -> Result<Caller, ApiError> {
    if state.ctx.cfg.readonly {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "ADMIN_FORBIDDEN_READONLY",
            "管理面处于只读模式",
        ));
    }
    let caller = require_read(state, headers)?;
    verify_csrf(&caller, headers)?;
    if !caller.is_operator() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "ADMIN_FORBIDDEN_ROLE",
            "玩家写操作需要操作员权限",
        ));
    }
    Ok(caller)
}

pub(super) fn session_ttl(cfg: &dtnext_config::ManageConfig) -> Duration {
    const MIN_SESSION_TTL_SECONDS: u64 = 60;
    Duration::from_secs(cfg.session_ttl_sec.max(MIN_SESSION_TTL_SECONDS))
}

fn cookie_header(sid: &str, max_age: u64) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={sid}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}"
    ))
    .expect("valid session cookie")
}
