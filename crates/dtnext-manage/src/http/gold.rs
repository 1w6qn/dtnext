use super::protocol::{json_ok, parse_input, ApiError};
use super::{backend_call, State};
use crate::auth;
use crate::backend::Backend;
use crate::token::rand_hex;
use bytes::Bytes;
use dtnext_ops::gold::{GoldEdit, GoldError};
use http_body_util::Full;
use hyper::header::HeaderMap;
use hyper::{Response, StatusCode};
use serde_json::json;
use std::time::{Duration, Instant};

const GOLD_GRANT_TTL: Duration = Duration::from_secs(300);

pub(super) struct GoldGrant {
    uid: String,
    expires: Instant,
    prepared: Option<(i64, i64)>,
}

pub(super) async fn issue_gold_grant<B: Backend>(
    state: &State<B>,
    uid: &str,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    let (game_port, manage_port) = state
        .lua_console_ports
        .ok_or_else(|| ApiError::not_found("本机 Lua 控制台写入未启用"))?;
    if uid.is_empty() || uid.chars().count() > 64 || uid.chars().any(char::is_control) {
        return Err(ApiError::invalid_param("UID 无效"));
    }
    if backend_call(state.ctx.backend.player_meta(uid))
        .await?
        .is_none()
    {
        return Err(ApiError::not_found("目标玩家不存在"));
    }
    let token = rand_hex::<16>();
    let now = Instant::now();
    let mut grants = state.gold_grants.lock().expect("gold grant table poisoned");
    grants.retain(|_, grant| grant.expires > now);
    if grants.len() >= 64 {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "ADMIN_GRANT_LIMIT",
            "请等待旧授权码过期",
        ));
    }
    grants.insert(
        token.clone(),
        GoldGrant {
            uid: uid.to_owned(),
            expires: now + GOLD_GRANT_TTL,
            prepared: None,
        },
    );
    tracing::info!(uid, request_id = rid, "issued scoped console gold grant");
    Ok(json_ok(
        rid,
        json!({"grantToken": format!("{game_port}.{manage_port}.{token}"), "expiresIn": GOLD_GRANT_TTL.as_secs()}),
    ))
}

pub(super) async fn use_gold_grant<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    uid: &str,
    body: &Bytes,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    if state.lua_console_ports.is_none() {
        return Err(ApiError::not_found("本机 Lua 控制台写入未启用"));
    }
    let token = auth::bearer(headers)
        .filter(|value| value.len() == 32)
        .ok_or_else(ApiError::unauthorized)?;
    let edit: GoldEdit = parse_input(body, "龙门币请求无效")?;
    {
        let now = Instant::now();
        let mut grants = state.gold_grants.lock().expect("gold grant table poisoned");
        grants.retain(|_, grant| grant.expires > now);
        let grant = grants
            .get(&token)
            .filter(|grant| grant.uid == uid)
            .ok_or_else(ApiError::unauthorized)?;
        if let Some(expected) = edit.expected {
            if grant.prepared != Some((expected, edit.gold)) {
                return Err(ApiError::invalid_param("请先预览相同的余额变更"));
            }
            grants.remove(&token);
        }
    }
    let preview = edit.expected.is_none();
    let new_gold = edit.gold;
    let result = state
        .ctx
        .backend
        .operator_gold(uid, edit, rid)
        .await
        .map_err(ApiError::delivery)?
        .map_err(|error| match error {
            GoldError::Invalid => ApiError::invalid_param("无效的余额或玩家存档"),
            GoldError::Missing => ApiError::not_found("目标玩家不存在"),
            GoldError::Conflict => ApiError::new(
                StatusCode::CONFLICT,
                "ADMIN_GOLD_CONFLICT",
                "当前余额已变更，请重新授权并预览",
            ),
            GoldError::Storage => ApiError::shard_unavailable(),
        })?;
    if preview {
        let before = result["before"]
            .as_i64()
            .ok_or_else(ApiError::shard_unavailable)?;
        let mut grants = state.gold_grants.lock().expect("gold grant table poisoned");
        let grant = grants
            .get_mut(&token)
            .filter(|grant| grant.expires > Instant::now())
            .ok_or_else(ApiError::unauthorized)?;
        grant.prepared = Some((before, new_gold));
    }
    Ok(json_ok(rid, result))
}
