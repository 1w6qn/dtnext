use super::protocol::{only_get, only_post, parse_input, ApiError, Reply};
use super::AdminRequest;
use crate::auth;
use crate::backend::Backend;
use crate::session::{Role, Session};
use crate::token::rand_hex;
use hyper::header::{HeaderValue, SET_COOKIE};
use hyper::StatusCode;
use serde::Deserialize;
use serde_json::json;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const TICKET_TTL: Duration = Duration::from_secs(60);
const COOKIE_NAME: &str = "dn_admin";

#[derive(Default)]
pub(super) struct Tickets(RefCell<HashMap<String, Instant>>);

impl Tickets {
    fn issue(&self) -> String {
        let now = Instant::now();
        let ticket = rand_hex::<24>();
        let mut tickets = self.0.borrow_mut();
        tickets.retain(|_, expiry| *expiry >= now);
        tickets.insert(ticket.clone(), now + TICKET_TTL);
        ticket
    }

    fn redeem(&self, ticket: &str) -> bool {
        let now = Instant::now();
        self.0
            .borrow_mut()
            .remove(ticket)
            .is_some_and(|expiry| expiry >= now)
    }
}

pub(super) enum Caller<'a> {
    Bearer,
    Cookie { sid: &'a str, session: Session },
}

impl Caller<'_> {
    pub(super) fn is_operator(&self) -> bool {
        match self {
            Self::Bearer => true,
            Self::Cookie { session, .. } => session.role == Role::Operator,
        }
    }
}

impl<B: Backend> AdminRequest<'_, B> {
    fn authenticate(&self) -> Result<Caller<'_>, ApiError> {
        let ctx = &self.state.ctx;
        if let Some(token) = auth::bearer(self.headers) {
            if ctx.token.verify(token) {
                return Ok(Caller::Bearer);
            }
            tracing::warn!(fingerprint = %ctx.token.fingerprint(), "admin auth failed: bearer token mismatch");
        }
        let sid = auth::cookie(self.headers, COOKIE_NAME).ok_or_else(ApiError::unauthorized)?;
        let session = ctx
            .sessions
            .get(sid, self.session_ttl())
            .ok_or_else(ApiError::unauthorized)?;
        Ok(Caller::Cookie { sid, session })
    }

    pub(super) fn authorize_read(&self) -> Result<Caller<'_>, ApiError> {
        only_get(self.method)?;
        self.authenticate()
    }

    pub(super) fn authorize_read_or_write<T>(
        &self,
        body: T,
    ) -> Result<(Caller<'_>, Option<T>), ApiError> {
        if auth::is_read(self.method) {
            Ok((self.authenticate()?, None))
        } else {
            Ok((self.authorize_write()?, Some(body)))
        }
    }

    fn checked_caller(&self) -> Result<Caller<'_>, ApiError> {
        let caller = self.authenticate()?;
        if let Caller::Cookie { session, .. } = &caller {
            let given = self
                .headers
                .get("x-csrf-token")
                .and_then(|v| v.to_str().ok());
            if given != Some(session.csrf.as_str()) {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "ADMIN_FORBIDDEN_CSRF",
                    "CSRF 校验失败",
                ));
            }
        }
        Ok(caller)
    }

    // 登出和抓包维护不修改玩家，管理面只读时仍允许有凭据的请求。
    pub(super) fn authorize_session_action(&self) -> Result<Caller<'_>, ApiError> {
        only_post(self.method)?;
        self.checked_caller()
    }

    pub(super) fn authorize_write(&self) -> Result<Caller<'_>, ApiError> {
        only_post(self.method)?;
        if self.state.ctx.cfg.readonly {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "ADMIN_FORBIDDEN_READONLY",
                "管理面处于只读模式",
            ));
        }
        let caller = self.checked_caller()?;
        if !caller.is_operator() {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "ADMIN_FORBIDDEN_ROLE",
                "玩家写操作需要操作员权限",
            ));
        }
        Ok(caller)
    }

    pub(super) fn require_local(&self, code: &'static str, message: &str) -> Result<(), ApiError> {
        if self.state.local_listener {
            Ok(())
        } else {
            Err(ApiError::new(StatusCode::FORBIDDEN, code, message))
        }
    }

    pub(super) fn session_ttl(&self) -> Duration {
        Duration::from_secs(self.state.ctx.cfg.session_ttl_sec.max(60))
    }

    pub(super) fn session_ticket(&self, body: &[u8]) -> Reply {
        only_post(self.method)?;
        #[derive(Deserialize)]
        struct TicketRequest {
            token: String,
        }
        let input: TicketRequest;
        let token = match auth::bearer(self.headers) {
            Some(token) => token,
            None => {
                input = parse_input(body, "缺少 token 字段")?;
                &input.token
            }
        };
        if !self.state.ctx.token.verify(token) {
            tracing::warn!(fingerprint = %self.state.ctx.token.fingerprint(), "admin auth failed: ticket token mismatch");
            return Err(ApiError::unauthorized());
        }
        self.ok(json!({ "ticket": self.state.tickets.issue(), "expiresIn": TICKET_TTL.as_secs() }))
    }

    pub(super) fn session_login(&self, body: &[u8]) -> Reply {
        only_post(self.method)?;
        #[derive(Deserialize)]
        struct Login {
            ticket: String,
        }
        let login: Login = parse_input(body, "缺少 ticket 字段")?;
        if !self.state.tickets.redeem(&login.ticket) {
            tracing::warn!(fingerprint = %self.state.ctx.token.fingerprint(), "admin login failed: invalid ticket");
            return Err(ApiError::unauthorized());
        }
        let ttl = self.session_ttl();
        let (sid, csrf) = self.state.ctx.sessions.insert(Role::Operator, ttl);
        let mut resp =
            self.ok(json!({"csrf": csrf, "role": "operator", "expiresIn": ttl.as_secs()}))?;
        resp.headers_mut()
            .append(SET_COOKIE, cookie_header(&sid, ttl.as_secs()));
        Ok(resp)
    }

    pub(super) fn session_logout(&self) -> Reply {
        if let Caller::Cookie { sid, .. } = self.authorize_session_action()? {
            self.state.ctx.sessions.remove(sid);
        }
        let mut resp = self.ok(json!({ "loggedOut": true }))?;
        resp.headers_mut().append(SET_COOKIE, cookie_header("", 0));
        Ok(resp)
    }
}

fn cookie_header(sid: &str, max_age: u64) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={sid}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}"
    ))
    .expect("valid session cookie")
}
