use super::protocol::{only_post, parse_input, ApiError, Reply};
use super::{backend_call, AdminRequest};
use crate::auth;
use crate::backend::Backend;
use crate::token::rand_hex;
use dtnext_ops::gold::{GoldEdit, GoldError};
use hyper::StatusCode;
use serde_json::json;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const GOLD_GRANT_TTL: Duration = Duration::from_secs(300);
const GRANT_LIMIT: usize = 64;

struct GoldGrant {
    uid: String,
    expires: Instant,
    prepared: Option<(i64, i64)>,
}

#[derive(Default)]
pub(super) struct GoldGrants(RefCell<HashMap<String, GoldGrant>>);

impl GoldGrants {
    fn issue(&self, uid: &str) -> Result<String, ApiError> {
        let now = Instant::now();
        let mut grants = self.0.borrow_mut();
        grants.retain(|_, grant| grant.expires > now);
        if grants.len() >= GRANT_LIMIT {
            return Err(ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "ADMIN_GRANT_LIMIT",
                "请等待旧授权码过期",
            ));
        }
        let token = rand_hex::<16>();
        grants.insert(
            token.clone(),
            GoldGrant {
                uid: uid.to_owned(),
                expires: now + GOLD_GRANT_TTL,
                prepared: None,
            },
        );
        Ok(token)
    }

    fn admit(&self, token: &str, uid: &str, edit: &GoldEdit) -> Result<(), ApiError> {
        let mut grants = self.0.borrow_mut();
        let grant = grants
            .get(token)
            .filter(|grant| grant.uid == uid && grant.expires > Instant::now())
            .ok_or_else(ApiError::unauthorized)?;
        if let Some(expected) = edit.expected {
            if grant.prepared != Some((expected, edit.gold)) {
                return Err(ApiError::invalid_param("请先预览相同的余额变更"));
            }
            // 投递前消耗，回执丢失时也不能重复写入。
            grants.remove(token);
        }
        Ok(())
    }

    fn remember_preview(&self, token: &str, before: i64, after: i64) -> Result<(), ApiError> {
        let mut grants = self.0.borrow_mut();
        let grant = grants
            .get_mut(token)
            .filter(|grant| grant.expires > Instant::now())
            .ok_or_else(ApiError::unauthorized)?;
        grant.prepared = Some((before, after));
        Ok(())
    }
}

impl<B: Backend> AdminRequest<'_, B> {
    fn console_ports(&self) -> Result<(u16, u16), ApiError> {
        self.state
            .lua_console_ports
            .ok_or_else(|| ApiError::not_found("本机 Lua 控制台写入未启用"))
    }

    pub(super) async fn issue_gold_grant(&self, uid: &str) -> Reply {
        self.authorize_write()?;
        let (game_port, manage_port) = self.console_ports()?;
        if uid.is_empty() || uid.chars().count() > 64 || uid.chars().any(char::is_control) {
            return Err(ApiError::invalid_param("UID 无效"));
        }
        if backend_call(self.state.ctx.backend.player_meta(uid))
            .await?
            .is_none()
        {
            return Err(ApiError::not_found("目标玩家不存在"));
        }
        let token = self.state.gold_grants.issue(uid)?;
        tracing::info!(
            uid,
            request_id = self.rid,
            "issued scoped console gold grant"
        );
        self.ok(json!({"grantToken": format!("{game_port}.{manage_port}.{token}"), "expiresIn": GOLD_GRANT_TTL.as_secs()}))
    }

    pub(super) async fn use_gold_grant(&self, uid: &str, body: &[u8]) -> Reply {
        only_post(self.method)?;
        self.console_ports()?;
        let token = auth::bearer(self.headers)
            .filter(|value| value.len() == 32)
            .ok_or_else(ApiError::unauthorized)?;
        let edit: GoldEdit = parse_input(body, "龙门币请求无效")?;
        self.state.gold_grants.admit(token, uid, &edit)?;
        let preview = edit.expected.is_none().then_some(edit.gold);
        let result = self
            .state
            .ctx
            .backend
            .operator_gold(uid, edit, self.rid)
            .await
            .map_err(ApiError::delivery)?
            .map_err(ApiError::from)?;
        if let Some(after) = preview {
            let before = result["before"]
                .as_i64()
                .ok_or_else(ApiError::shard_unavailable)?;
            self.state
                .gold_grants
                .remember_preview(token, before, after)?;
        }
        self.ok(result)
    }
}

impl From<GoldError> for ApiError {
    fn from(error: GoldError) -> Self {
        match error {
            GoldError::Invalid => Self::invalid_param("无效的余额或玩家存档"),
            GoldError::Missing => Self::not_found("目标玩家不存在"),
            GoldError::Conflict => Self::new(
                StatusCode::CONFLICT,
                "ADMIN_GOLD_CONFLICT",
                "当前余额已变更，请重新授权并预览",
            ),
            GoldError::Storage => Self::shard_unavailable(),
        }
    }
}
