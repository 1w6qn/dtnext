mod alipay;
mod wechat;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::Bytes;
use dtnext_config::ExternalPayConfig;
use dtnext_rules::PayOrder;
use dtnext_rules::pay::{ExternalPayOrder, STATUS_CREATED};
use dtnext_shard::player_ops::pay::{ExternalPayCommand, PayPlatformCheckouts, PaymentNotice};
use futures_util::future::join_all;
use http::{HeaderMap, StatusCode};
use hyper::Response;
use rand::{RngCore, rngs::OsRng};
use ring::{rand::SystemRandom, signature};
use rsa::{
    RsaPublicKey,
    pkcs1::{DecodeRsaPublicKey, EncodeRsaPublicKey},
    pkcs8::DecodePublicKey,
    traits::PublicKeyParts,
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    time::Duration,
};
use subtle::ConstantTimeEq;
use url::Url;

use crate::server::bindings::PlayerResponse;
use crate::server::{ServerState, bad_request, json_ok, service_unavailable, shard_error, unauthorized};

const CHECKOUT_SECONDS: i64 = 900;
pub(in crate::server) const BODY_LIMIT: usize = 64 * 1024;

#[derive(Debug)]
pub(crate) enum PayError {
    Config,
    Invalid,
    Upstream,
}

struct Keys {
    secret: signature::RsaKeyPair,
    platform_der: Vec<u8>,
}

impl Keys {
    fn sign(&self, message: &[u8]) -> Result<String, PayError> {
        let mut out = vec![0; self.secret.public().modulus_len()];
        self.secret
            .sign(
                &signature::RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                message,
                &mut out,
            )
            .map_err(|_| PayError::Upstream)?;
        Ok(STANDARD.encode(out))
    }

    fn verify(&self, message: &[u8], signature: &str) -> Result<(), PayError> {
        let raw = STANDARD.decode(signature).map_err(|_| PayError::Invalid)?;
        signature::UnparsedPublicKey::new(
            &signature::RSA_PKCS1_2048_8192_SHA256,
            &self.platform_der,
        )
        .verify(message, &raw)
        .map_err(|_| PayError::Invalid)
    }
}

fn load_keys(private_path: &str, public_path: &str) -> Result<Keys, PayError> {
    let private =
        zeroize::Zeroizing::new(std::fs::read(private_path).map_err(|_| PayError::Config)?);
    let public = std::fs::read_to_string(public_path).map_err(|_| PayError::Config)?;
    let (label, private_der) = pem_rfc7468::decode_vec(&private).map_err(|_| PayError::Config)?;
    let private_der = zeroize::Zeroizing::new(private_der);
    let secret = match label {
        "PRIVATE KEY" => signature::RsaKeyPair::from_pkcs8(&private_der),
        "RSA PRIVATE KEY" => signature::RsaKeyPair::from_der(&private_der),
        _ => return Err(PayError::Config),
    }
    .map_err(|_| PayError::Config)?;
    let public = RsaPublicKey::from_public_key_pem(&public)
        .or_else(|_| RsaPublicKey::from_pkcs1_pem(&public))
        .map_err(|_| PayError::Config)?;
    let private_public =
        RsaPublicKey::from_pkcs1_der(secret.public().as_ref()).map_err(|_| PayError::Config)?;
    if !(2048..=8192).contains(&public.n().bits()) || private_public.n() == public.n() {
        return Err(PayError::Config);
    }
    let platform_der = public
        .to_pkcs1_der()
        .map_err(|_| PayError::Config)?
        .as_bytes()
        .to_vec();
    Ok(Keys {
        secret,
        platform_der,
    })
}

fn now() -> i64 {
    dtnext_config::clock::wall_seconds() as i64
}

fn random_hex<const N: usize>() -> String {
    let mut bytes = [0u8; N];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn nonce() -> String {
    random_hex::<16>()
}

struct Charge {
    id: String,
    cents: i64,
    subject: String,
    notify_url: String,
    expires_at: i64,
}

struct Paid {
    order_id: String,
    transaction_id: String,
    cents: i64,
}

enum Provider {
    Wechat(wechat::Wechat),
    Alipay(alipay::Alipay),
}

struct Merchant {
    account: String,
    provider: Provider,
}

impl Merchant {
    fn channel(&self) -> &'static str {
        match self.provider {
            Provider::Wechat(_) => "wechat",
            Provider::Alipay(_) => "alipay",
        }
    }
    async fn create(&self, charge: &Charge) -> Result<(&'static str, String), PayError> {
        match &self.provider {
            Provider::Wechat(provider) => provider.create(charge).await.map(|v| ("codeUrl", v)),
            Provider::Alipay(provider) => provider.create(charge).map(|v| ("checkoutUrl", v)),
        }
    }
    async fn query(&self, order_id: &str) -> Result<Option<Paid>, PayError> {
        match &self.provider {
            Provider::Wechat(provider) => provider.query(order_id).await,
            Provider::Alipay(provider) => provider.query(order_id).await,
        }
    }
    fn verify_notification(&self, headers: &HeaderMap, body: &[u8]) -> Result<Paid, PayError> {
        match &self.provider {
            Provider::Wechat(provider) => provider.notify(headers, body),
            Provider::Alipay(provider) => provider.notify(body),
        }
    }
}

pub(crate) struct Gateway {
    token: [u8; 32],
    notify_base: Url,
    prices: BTreeMap<i64, i64>,
    wechat: Option<Merchant>,
    alipay: Option<Merchant>,
}

impl Gateway {
    pub(crate) fn new(cfg: &ExternalPayConfig) -> Result<Self, PayError> {
        let token = std::env::var(&cfg.access_token_env).map_err(|_| PayError::Config)?;
        if token.len() < 32
            || token.len() > 256
            || !token
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err(PayError::Config);
        }
        let notify_base = Url::parse(&cfg.notify_base_url).map_err(|_| PayError::Config)?;
        if notify_base.scheme() != "https"
            || notify_base.host_str().is_none()
            || !notify_base.username().is_empty()
            || notify_base.password().is_some()
            || notify_base.query().is_some()
            || notify_base.fragment().is_some()
            || notify_base.path() != "/"
        {
            return Err(PayError::Config);
        }
        let prices = cfg
            .prices_cents
            .iter()
            .map(|(id, cents)| {
                let store_id = id
                    .parse::<i64>()
                    .ok()
                    .filter(|v| *v > 0 && v.to_string() == *id)
                    .ok_or(PayError::Config)?;
                if !(1..=i64::from(i32::MAX)).contains(cents) {
                    return Err(PayError::Config);
                }
                Ok((store_id, *cents))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        if prices.is_empty() || (cfg.wechat.is_none() && cfg.alipay.is_none()) {
            return Err(PayError::Config);
        }
        let http = reqwest::Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .user_agent("DoctorateNext/1")
            .build()
            .map_err(|_| PayError::Config)?;
        let wechat = cfg
            .wechat
            .as_ref()
            .map(|cfg| {
                let provider = wechat::Wechat::new(cfg, http.clone())?;
                Ok(Merchant {
                    account: format!("{}:{}", cfg.app_id, cfg.mch_id),
                    provider: Provider::Wechat(provider),
                })
            })
            .transpose()?;
        let alipay = cfg
            .alipay
            .as_ref()
            .map(|cfg| {
                let provider = alipay::Alipay::new(cfg, http.clone())?;
                Ok(Merchant {
                    account: format!("{}:{}:{}", cfg.app_id, cfg.seller_id, cfg.sandbox),
                    provider: Provider::Alipay(provider),
                })
            })
            .transpose()?;
        Ok(Self {
            token: Sha256::digest(token.as_bytes()).into(),
            notify_base,
            prices,
            wechat,
            alipay,
        })
    }
    fn get(&self, channel: &str) -> Option<&Merchant> {
        match channel {
            "wechat" => self.wechat.as_ref(),
            "alipay" => self.alipay.as_ref(),
            _ => None,
        }
    }
    fn authorized(&self, headers: &HeaderMap) -> bool {
        let mut authorization = headers.get_all(http::header::AUTHORIZATION).iter();
        let token = authorization
            .next()
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));
        authorization.next().is_none()
            && token.is_some_and(|token| {
                let got: [u8; 32] = Sha256::digest(token.as_bytes()).into();
                self.token.ct_eq(&got).into()
            })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Create {
    channel: String,
    store_id: i64,
    good_id: String,
    request_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Status {
    order_id: String,
}

fn tokenized(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn order_shard(id: &str) -> Option<usize> {
    if id.len() != 32
        || !id
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return None;
    }
    usize::from_str_radix(&id[..4], 16).ok()
}

fn public(order: &PayOrder) -> serde_json::Value {
    let expires = order.external.as_ref().map(|e| e.expires_at);
    let status = if order.status == STATUS_CREATED && expires.is_some_and(|ts| ts <= now()) {
        "expired"
    } else {
        order.status.as_str()
    };
    json!({ "orderId": order.order_id, "status": status, "channel": order.external.as_ref().map(|e| e.channel.as_str()),
        "goodId": order.good_id, "amountCents": order.amount, "currency":"CNY", "expiresAt": expires,
        "deliveredAt": order.delivered_at })
}

async fn shard(
    state: &ServerState,
    index: usize,
    now: i64,
    command: ExternalPayCommand,
) -> Result<PayOrder, PlayerResponse> {
    let handle = state.router.handle_at(index).ok_or_else(bad_request)?;
    let result = command
        .try_execute(handle, now)
        .await
        .map_err(|_| service_unavailable())?;
    match result {
        Ok(out) => dtnext_json::from_slice(&out.bytes).map_err(|_| service_unavailable()),
        Err(error) => Err(shard_error(error)),
    }
}

/// 原生轮询只接受已登录玩家在本服创建的订单。订单号与渠道均来自分片，
/// 不能由客户端指定，也不返回商户、流水号或支付参数。
pub(super) async fn poll(state: &ServerState, uid: &str, game_now: i64) -> Vec<PaymentNotice> {
    let Some(gateway) = &state.external_pay else { return Vec::new() };
    let pending = PayPlatformCheckouts { checkout_now: now() };
    let Some(Ok(checkouts)) = crate::server::send_to_shard(state, uid, game_now, pending).await else {
        tracing::warn!("读取待查平台订单失败，仍返回本地待领取订单");
        return Vec::new();
    };
    let shard = state.router.handle_for(uid).id;
    // 创建时限制同一账号至多五笔有效待付款订单。并发查询，按原列表顺序合并。
    let queries = checkouts.into_iter().map(|order| async move {
        if order_shard(&order.order_id) != Some(shard) {
            return None;
        }
        let merchant = gateway.get(&order.channel).filter(|m| m.account == order.merchant)?;
        match merchant.query(&order.order_id).await {
            Ok(Some(paid)) if paid.order_id == order.order_id && paid.cents == order.cents => {
                Some(PaymentNotice {
                    order_id: paid.order_id,
                    channel: order.channel,
                    merchant: order.merchant,
                    transaction_id: paid.transaction_id,
                    cents: paid.cents,
                })
            }
            Ok(None) => None,
            _ => {
                tracing::warn!(channel = merchant.channel(), "平台查单失败或金额不符，保留本地订单");
                None
            }
        }
    });
    join_all(queries).await.into_iter().flatten().collect()
}

async fn settle(
    state: &ServerState,
    now: i64,
    merchant: &Merchant,
    paid: Paid,
) -> Result<PayOrder, PlayerResponse> {
    let index = order_shard(&paid.order_id).ok_or_else(bad_request)?;
    shard(
        state,
        index,
        now,
        ExternalPayCommand::Paid {
            order_id: paid.order_id,
            channel: merchant.channel().into(),
            merchant: merchant.account.clone(),
            transaction_id: paid.transaction_id,
            cents: paid.cents,
        },
    )
    .await
}

async fn create_checkout(
    state: &ServerState,
    gateway: &Gateway,
    game_now: i64,
    uid: &str,
    req: Create,
) -> Result<serde_json::Value, PlayerResponse> {
    let uid_shard = state.router.handle_for(uid).id;
    if !tokenized(&req.request_id, 64) || !tokenized(&req.good_id, 100) || uid_shard > 0xffff {
        return Err(bad_request());
    }
    let Some(merchant) = gateway.get(&req.channel) else {
        return Err(bad_request());
    };
    let checkout_now = now();
    let order = match shard(
        state,
        uid_shard,
        game_now,
        ExternalPayCommand::Create {
            uid: uid.to_string(),
            store_id: req.store_id,
            good_id: req.good_id,
            configured_cents: gateway.prices.get(&req.store_id).copied(),
            order_id: format!("{uid_shard:04x}{}", random_hex::<14>()),
            checkout_now,
            external: ExternalPayOrder {
                channel: req.channel,
                merchant: merchant.account.clone(),
                request_id: req.request_id,
                expires_at: checkout_now + CHECKOUT_SECONDS,
                transaction_id: None,
            },
        },
    )
    .await
    {
        Ok(order) => order,
        Err(response) => return Err(response),
    };
    let mut out = public(&order);
    if out["status"] == "created" {
        let charge = Charge {
            id: order.order_id.clone(),
            cents: order.amount,
            subject: order.product_name,
            notify_url: gateway
                .notify_base
                .join(&format!("pay/external/notify/{}", merchant.channel()))
                .expect("fixed notification path")
                .to_string(),
            expires_at: order.external.expect("external order").expires_at,
        };
        match merchant.create(&charge).await {
            Ok((name, value)) => out[name] = json!(value),
            Err(_) => {
                // 订单已持久化。客户端复用 requestId 重试或按 orderId 对账，不另起订单。
                return Err(crate::server::json_status(
                    StatusCode::BAD_GATEWAY,
                    serde_json::to_vec(&json!({
                        "orderId": charge.id, "error": "payment_gateway_unavailable",
                    }))
                    .expect("JSON response"),
                ));
            }
        }
    }
    Ok(out)
}

/// 可信前端在客户端 DTO 外显式提供网关与幂等键；Bearer 权限不变。
pub(super) async fn create_native(
    state: &ServerState,
    game_now: i64,
    uid: &str,
    headers: &HeaderMap,
    version: dtnext_contract::encode::PayCreateVersion,
    store_id: i64,
    good_id: String,
    channel: String,
    request_id: String,
) -> PlayerResponse {
    let Some(gateway) = &state.external_pay else {
        return service_unavailable();
    };
    if !gateway.authorized(headers) {
        return unauthorized();
    }
    let output = match create_checkout(state, gateway, game_now, uid, Create {
        store_id, good_id, channel, request_id,
    }).await {
        Ok(output) => output,
        Err(reply) => return reply,
    };
    let order_id = output["orderId"].as_str().expect("checkout order id");
    let extension = serde_json::to_vec(&output.to_string()).expect("checkout extension");
    let id = serde_json::to_vec(order_id).expect("checkout id");
    let result = i64::from(output["status"] == "expired");
    json_ok(version.body(
        result, &id, &extension,
        if result == 0 { b"\"\"" } else { "\"支付订单已过期\"".as_bytes() },
    ))
}

pub(super) async fn authenticated(
    state: &ServerState,
    game_now: i64,
    uid: &str,
    headers: &HeaderMap,
    body: &[u8],
    create: bool,
) -> PlayerResponse {
    let Some(gateway) = &state.external_pay else {
        return service_unavailable();
    };
    if !gateway.authorized(headers) {
        return unauthorized();
    }
    let uid_shard = state.router.handle_for(uid).id;
    if create {
        let Ok(req) = dtnext_json::from_slice::<Create>(body) else {
            return bad_request();
        };
        return match create_checkout(state, gateway, game_now, uid, req).await {
            Ok(out) => json_ok(serde_json::to_vec(&out).expect("JSON response")),
            Err(response) => response,
        };
    }
    let Ok(req) = dtnext_json::from_slice::<Status>(body) else {
        return bad_request();
    };
    if order_shard(&req.order_id) != Some(uid_shard) {
        return bad_request();
    }
    let mut order = match shard(
        state,
        uid_shard,
        game_now,
        ExternalPayCommand::Lookup {
            uid: uid.to_string(),
            order_id: req.order_id,
        },
    )
    .await
    {
        Ok(order) => order,
        Err(response) => return response,
    };
    if order.status == STATUS_CREATED {
        let Some(merchant) = order.external.as_ref().and_then(|ext| {
            gateway
                .get(&ext.channel)
                .filter(|merchant| merchant.account == ext.merchant)
        }) else {
            return service_unavailable();
        };
        match merchant.query(&order.order_id).await {
            Ok(Some(paid)) if paid.order_id == order.order_id => {
                match settle(state, game_now, merchant, paid).await {
                    Ok(current) => order = current,
                    Err(response) => return response,
                }
            }
            Ok(None) => {}
            _ => {
                return crate::server::json_status(
                    StatusCode::BAD_GATEWAY,
                    b"{\"error\":\"payment_gateway_unavailable\"}".to_vec(),
                );
            }
        }
    }
    json_ok(serde_json::to_vec(&public(&order)).expect("JSON response"))
}

pub(super) async fn notification(
    state: &ServerState,
    game_now: i64,
    channel: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> PlayerResponse {
    let Some(merchant) = state.external_pay.as_ref().and_then(|g| g.get(channel)) else {
        return service_unavailable();
    };
    let paid = match merchant.verify_notification(headers, body) {
        Ok(paid) => paid,
        Err(_) => return failure(channel, StatusCode::BAD_REQUEST),
    };
    if let Err(response) = settle(state, game_now, merchant, paid).await {
        return failure(channel, response.status());
    }
    if channel == "wechat" {
        Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(Bytes::new())
            .expect("204")
    } else {
        Response::builder()
            .header(http::header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(Bytes::from_static(b"success"))
            .expect("Alipay ack")
    }
}

fn failure(channel: &str, status: StatusCode) -> PlayerResponse {
    if channel == "wechat" {
        crate::server::json_status(
            status,
            br#"{"code":"FAIL","message":"payment notification rejected"}"#.to_vec(),
        )
    } else {
        Response::builder()
            .status(status)
            .header(http::header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(Bytes::from_static(b"failure"))
            .expect("Alipay failure ack")
    }
}
